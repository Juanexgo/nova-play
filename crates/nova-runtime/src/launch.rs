//! Execución controlada e monitorizada de lanzamentos (Fase 8 / M9).
//!
//! NOVA só executa o binario de runtime e o xogo que o usuario escolle
//! explícitamente, sen shell intermedio (`Command::arg`, nunca `sh -c`), cun
//! prefixo propio (`WINEPREFIX`), e monitoriza o proceso e os seus fillos.
//! Non descarga nada, non instala runtimes e non modifica o sistema.

use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const MAX_EXTRA_ARGS: usize = 16;
pub const MAX_ARG_CHARS: usize = 500;
pub const MAX_LOG_TAIL_BYTES: usize = 16 * 1024;
pub const MAX_LAUNCH_TIMEOUT_SECS: u64 = 24 * 60 * 60;
const SAMPLE_INTERVAL: Duration = Duration::from_millis(250);
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const TERM_GRACE: Duration = Duration::from_secs(3);

/// Estado compartido dos lanzamentos vivos (id → control).
pub type LaunchRegistry = Arc<Mutex<HashMap<String, ActiveLaunch>>>;

#[derive(Debug, Clone)]
pub struct ActiveLaunch {
    pub pid: u32,
    pub cancel: Arc<AtomicBool>,
}

impl ActiveLaunch {
    pub fn new(pid: u32) -> Self {
        ActiveLaunch {
            pid,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

pub fn new_registry() -> LaunchRegistry {
    Arc::new(Mutex::new(HashMap::new()))
}

/// Valida que o executable existe, é un ficheiro regular e ten permiso de
/// execución. Non segue symlinks máis alá do propio ficheiro.
pub fn validate_executable(path: &Path) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|e| format!("executable {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if meta.permissions().mode() & 0o111 == 0 {
        return Err(format!("{} is not executable", path.display()));
    }
    Ok(())
}

/// Valida e normaliza argumentos adicionais (sen NUL, sen caracteres de
/// control, límites).
pub fn validate_extra_args(args: &[String]) -> Result<Vec<String>, String> {
    if args.len() > MAX_EXTRA_ARGS {
        return Err(format!(
            "too many extra arguments ({} > {MAX_EXTRA_ARGS})",
            args.len()
        ));
    }
    let mut out = Vec::with_capacity(args.len());
    for (i, a) in args.iter().enumerate() {
        let trimmed = a.trim();
        if trimmed.is_empty() {
            return Err(format!("extra argument[{i}] is empty"));
        }
        if trimmed.chars().count() > MAX_ARG_CHARS {
            return Err(format!(
                "extra argument[{i}] exceeds {MAX_ARG_CHARS} characters"
            ));
        }
        if trimmed.chars().any(|c| c.is_control()) {
            return Err(format!(
                "extra argument[{i}] contains control characters"
            ));
        }
        out.push(trimmed.to_string());
    }
    Ok(out)
}

/// Parámetros validados para lanzar un xogo cun runtime.
#[derive(Debug, Clone)]
pub struct LaunchSpec {
    pub launch_id: String,
    pub game_path: PathBuf,
    pub runtime_executable: PathBuf,
    pub extra_args: Vec<String>,
    pub prefix_dir: PathBuf,
    /// Límite opcional; ao superarse envíase SIGTERM ao grupo e, tras 3 s,
    /// SIGKILL. `None` = sen límite automático.
    pub timeout_secs: Option<u64>,
}

/// Resultado final dun lanzamento (composto polo monitor).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LaunchResult {
    /// `exited` | `timed_out` | `cancelled` | `failed`
    pub status: String,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub duration_ms: u64,
    pub stdout_tail: String,
    pub stderr_tail: String,
    pub peak_rss_bytes: Option<u64>,
    pub peak_cpu_percent: Option<f64>,
    pub avg_cpu_percent: Option<f64>,
    pub samples: u32,
    pub error: Option<String>,
}

/// Inicia o proceso e lanza os fíos de monitorización. Devolve o PID.
///
/// `on_finish` execútase exactamente unha vez no fío monitor cando o proceso
/// remata (incluíndo timeout/cancelación). Se o spawn falla, devolve `Err` e
/// non se rexistra nada.
pub fn spawn_launch(
    spec: LaunchSpec,
    registry: &LaunchRegistry,
    on_finish: Box<dyn FnOnce(LaunchResult) + Send>,
) -> Result<u32, String> {
    validate_executable(&spec.runtime_executable)?;
    if !spec.game_path.is_file() {
        return Err(format!(
            "game executable {} does not exist or is not a file",
            spec.game_path.display()
        ));
    }
    fs::create_dir_all(&spec.prefix_dir)
        .map_err(|e| format!("cannot create prefix {}: {e}", spec.prefix_dir.display()))?;

    let mut cmd = Command::new(&spec.runtime_executable);
    cmd.arg(&spec.game_path);
    for a in &spec.extra_args {
        cmd.arg(a);
    }
    if let Some(parent) = spec.game_path.parent() {
        cmd.current_dir(parent);
    }
    cmd.env("WINEPREFIX", &spec.prefix_dir);
    cmd.env("NOVA_LAUNCH_ID", &spec.launch_id);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    // Grupo de procesos propio: permítenos sinalar tamén os fillos do runtime
    // (xogo, subprocesos) sen tocar outros procesos do sistema.
    cmd.process_group(0);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn {}: {e}", spec.runtime_executable.display()))?;
    let pid = child.id();

    let active = ActiveLaunch::new(pid);
    let cancel = active.cancel.clone();
    registry
        .lock()
        .map_err(|_| "launch registry poisoned".to_string())?
        .insert(spec.launch_id.clone(), active);

    let stdout_buf = Arc::new(Mutex::new(TailBuffer::new(MAX_LOG_TAIL_BYTES)));
    let stderr_buf = Arc::new(Mutex::new(TailBuffer::new(MAX_LOG_TAIL_BYTES)));
    let readers_done = Arc::new(AtomicUsize::new(0));
    if let Some(out) = child.stdout.take() {
        spawn_reader(out, stdout_buf.clone(), readers_done.clone());
    } else {
        readers_done.fetch_add(1, Ordering::SeqCst);
    }
    if let Some(err) = child.stderr.take() {
        spawn_reader(err, stderr_buf.clone(), readers_done.clone());
    } else {
        readers_done.fetch_add(1, Ordering::SeqCst);
    }

    let launch_id = spec.launch_id.clone();
    let reg = registry.clone();
    thread::spawn(move || {
        let started = Instant::now();
        let timeout = spec.timeout_secs.map(Duration::from_secs);
        // Cando o monitor envía un sinal, lembra por que (cancelación ou
        // timeout). O estado final derívase disto aínda que o proceso saia
        // antes de que o bucle volva comprobar `try_wait`.
        let mut trigger: Option<&'static str> = None;
        let mut term_sent_at: Option<Instant> = None;
        let mut kill_sent = false;
        let mut peak_rss: Option<u64> = None;
        let mut peak_cpu: Option<f64> = None;
        let mut cpu_sum = 0.0f64;
        let mut samples: u32 = 0;
        let mut last_sample = started.checked_sub(SAMPLE_INTERVAL).unwrap_or(started);
        let exit_status;

        loop {
            let now = Instant::now();
            // Primeiro compróbanse cancelación/timeout para que o motivo do
            // sinal non se perda se o proceso remata inmediatamente.
            if trigger.is_none() && cancel.load(Ordering::SeqCst) {
                trigger = Some("cancelled");
                signal_group(pid, libc::SIGTERM);
                term_sent_at = Some(now);
            }
            if trigger.is_none() {
                if let Some(limit) = timeout {
                    if now.duration_since(started) >= limit {
                        trigger = Some("timed_out");
                        signal_group(pid, libc::SIGTERM);
                        term_sent_at = Some(now);
                    }
                }
            }
            if let Some(sent) = term_sent_at {
                if !kill_sent && now.duration_since(sent) >= TERM_GRACE {
                    signal_group(pid, libc::SIGKILL);
                    kill_sent = true;
                }
            }
            match child.try_wait() {
                Ok(Some(st)) => {
                    exit_status = Some(st);
                    break;
                }
                Ok(None) => {}
                Err(e) => {
                    eprintln!("nova-runtime: launch {launch_id}: try_wait failed: {e}");
                }
            }
            if last_sample.elapsed() >= SAMPLE_INTERVAL {
                last_sample = now;
                if let Some((cpu, rss)) = sample_process_tree(pid) {
                    samples += 1;
                    cpu_sum += cpu;
                    peak_cpu = Some(peak_cpu.map_or(cpu, |p: f64| p.max(cpu)));
                    peak_rss = Some(peak_rss.map_or(rss, |p| p.max(rss)));
                }
            }
            thread::sleep(POLL_INTERVAL);
        }

        // Dálle un instante aos lectores para drenar o que quede nos pipes.
        for _ in 0..10 {
            if readers_done.load(Ordering::SeqCst) >= 2 {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        if let Ok(mut map) = reg.lock() {
            map.remove(&launch_id);
        }

        let duration_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let stdout_tail = stdout_buf
            .lock()
            .map(|b| b.to_string_lossy())
            .unwrap_or_default();
        let stderr_tail = stderr_buf
            .lock()
            .map(|b| b.to_string_lossy())
            .unwrap_or_default();
        let status = match trigger {
            Some(reason) if exit_status.is_some() => reason.to_string(),
            _ => match exit_status {
                Some(_) => "exited".to_string(),
                None => "failed".to_string(),
            },
        };
        let result = LaunchResult {
            status,
            pid: Some(pid),
            exit_code: exit_status.and_then(|s| s.code()),
            signal: exit_status.and_then(|s| s.signal()),
            duration_ms,
            stdout_tail,
            stderr_tail,
            peak_rss_bytes: peak_rss,
            peak_cpu_percent: peak_cpu.map(round2),
            avg_cpu_percent: if samples > 0 {
                Some(round2(cpu_sum / samples as f64))
            } else {
                None
            },
            samples,
            error: None,
        };
        on_finish(result);
    });

    Ok(pid)
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Sinala todo o grupo de procesos creado no spawn (`-pid`).
fn signal_group(pid: u32, signal: i32) {
    unsafe {
        libc::kill(-(pid as libc::pid_t), signal);
    }
}

/// Pide deter un lanzamento activo (SIGTERM inmediato ao grupo).
pub fn request_stop(registry: &LaunchRegistry, launch_id: &str) -> bool {
    let pid = match registry.lock() {
        Ok(map) => map.get(launch_id).map(|a| {
            a.cancel.store(true, Ordering::SeqCst);
            a.pid
        }),
        Err(_) => None,
    };
    match pid {
        Some(pid) => {
            signal_group(pid, libc::SIGTERM);
            true
        }
        None => false,
    }
}

/// Sinala todos os lanzamentos activos para deterlos cando o core vai pechar.
pub fn shutdown_all(registry: &LaunchRegistry) -> usize {
    let entries: Vec<(String, u32)> = match registry.lock() {
        Ok(map) => map.iter().map(|(k, v)| (k.clone(), v.pid)).collect(),
        Err(_) => Vec::new(),
    };
    let mut n = 0;
    if let Ok(map) = registry.lock() {
        for (_, active) in map.iter() {
            active.cancel.store(true, Ordering::SeqCst);
        }
        drop(map);
    }
    for (_, pid) in entries {
        signal_group(pid, libc::SIGTERM);
        n += 1;
    }
    n
}

struct TailBuffer {
    buf: VecDeque<u8>,
    max: usize,
}

impl TailBuffer {
    fn new(max: usize) -> Self {
        TailBuffer {
            buf: VecDeque::with_capacity(max.min(4096)),
            max,
        }
    }

    fn push(&mut self, chunk: &[u8]) {
        if self.max == 0 {
            return;
        }
        if chunk.len() >= self.max {
            self.buf.clear();
            self.buf.extend(&chunk[chunk.len() - self.max..]);
            return;
        }
        let overflow = (self.buf.len() + chunk.len()).saturating_sub(self.max);
        for _ in 0..overflow {
            self.buf.pop_front();
        }
        self.buf.extend(chunk);
    }

    fn to_string_lossy(&self) -> String {
        let (a, b) = self.buf.as_slices();
        let mut v = Vec::with_capacity(a.len() + b.len());
        v.extend_from_slice(a);
        v.extend_from_slice(b);
        String::from_utf8_lossy(&v).to_string()
    }
}

fn spawn_reader<R: Read + Send + 'static>(
    mut reader: R,
    buf: Arc<Mutex<TailBuffer>>,
    readers_done: Arc<AtomicUsize>,
) {
    thread::spawn(move || {
        let mut tmp = [0u8; 8192];
        loop {
            match reader.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => {
                    if let Ok(mut b) = buf.lock() {
                        b.push(&tmp[..n]);
                    }
                }
                Err(_) => break,
            }
        }
        readers_done.fetch_add(1, Ordering::SeqCst);
    });
}

/// Muestrea CPU (%) e memoria residente (bytes) do proceso raíz e os seus
/// descendentes usando `/bin/ps`. Devolve `None` se o proceso xa non aparece.
fn sample_process_tree(root_pid: u32) -> Option<(f64, u64)> {
    let output = Command::new("/bin/ps")
        .args(["-ax", "-o", "pid=,ppid=,pcpu=,rss="])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut procs: Vec<(u32, u32, f64, u64)> = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 4 {
            continue;
        }
        let (Ok(pid), Ok(ppid), Ok(cpu), Ok(rss_kb)) = (
            parts[0].parse::<u32>(),
            parts[1].parse::<u32>(),
            parts[2].parse::<f64>(),
            parts[3].parse::<u64>(),
        ) else {
            continue;
        };
        procs.push((pid, ppid, cpu, rss_kb));
    }
    if !procs.iter().any(|(pid, _, _, _)| *pid == root_pid) {
        return None;
    }
    let mut selected: Vec<u32> = vec![root_pid];
    let mut i = 0;
    while i < selected.len() {
        let parent = selected[i];
        for (pid, ppid, _, _) in &procs {
            if *ppid == parent && !selected.contains(pid) {
                selected.push(*pid);
            }
        }
        i += 1;
    }
    let mut cpu = 0.0f64;
    let mut rss = 0u64;
    for (pid, _, c, r) in &procs {
        if selected.contains(pid) {
            cpu += *c;
            rss = rss.saturating_add(r.saturating_mul(1024));
        }
    }
    Some((cpu, rss))
}

/// Marca de tempo UTC para os rexistros de lanzamento.
pub fn now_iso() -> String {
    Utc::now().to_rfc3339()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn extra_args_are_validated() {
        assert_eq!(
            validate_extra_args(&[" -windowed ".into(), "1280x720".into()]).unwrap(),
            vec!["-windowed".to_string(), "1280x720".to_string()]
        );
        assert!(validate_extra_args(&["".into()]).is_err());
        assert!(validate_extra_args(&["bad\narg".into()]).is_err());
        assert!(validate_extra_args(&["x".repeat(MAX_ARG_CHARS + 1)]).is_err());
        let many: Vec<String> = (0..=MAX_EXTRA_ARGS).map(|_| "a".to_string()).collect();
        assert!(validate_extra_args(&many).is_err());
    }

    #[test]
    fn non_executable_files_are_rejected() {
        let dir = std::env::temp_dir().join(format!("nova-launch-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("not-exec.sh");
        fs::write(&f, b"#!/bin/sh\necho hi\n").unwrap();
        assert!(validate_executable(&f).unwrap_err().contains("not executable"));
        fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(validate_executable(&f).is_ok());
        assert!(validate_executable(&dir).is_err());
        assert!(validate_executable(&dir.join("missing")).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_buffer_keeps_last_bytes() {
        let mut b = TailBuffer::new(5);
        b.push(b"abc");
        b.push(b"defg");
        assert_eq!(b.to_string_lossy(), "cdefg");
        b.push(b"1234567890");
        assert_eq!(b.to_string_lossy(), "67890");
    }

    #[test]
    fn spawn_captures_exit_code_args_env_and_logs() {
        let dir = std::env::temp_dir().join(format!("nova-launch-run-{}", uuid::Uuid::new_v4()));
        let prefix = dir.join("prefix");
        fs::create_dir_all(&dir).unwrap();
        let runtime = dir.join("mock-runtime.sh");
        fs::write(
            &runtime,
            "#!/bin/sh\necho \"game=$1 arg=$2\"\necho \"prefix=$WINEPREFIX\"\necho \"err-line\" >&2\nexit 7\n",
        )
        .unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).unwrap();
        let game = dir.join("Game.exe");
        fs::write(&game, b"MZ").unwrap();
        let registry = new_registry();
        let (tx, rx) = mpsc::channel();
        let pid = spawn_launch(
            LaunchSpec {
                launch_id: "l1".into(),
                game_path: game.clone(),
                runtime_executable: runtime,
                extra_args: vec!["-windowed".into()],
                prefix_dir: prefix.clone(),
                timeout_secs: None,
            },
            &registry,
            Box::new(move |result| {
                let _ = tx.send(result);
            }),
        )
        .unwrap();
        assert!(pid > 0);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(result.status, "exited");
        assert_eq!(result.exit_code, Some(7));
        assert!(result.stdout_tail.contains(&format!("game={} arg=-windowed", game.display())));
        assert!(result.stdout_tail.contains(&format!("prefix={}", prefix.display())));
        assert!(result.stderr_tail.contains("err-line"));
        assert!(registry.lock().unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_and_timeout_terminate_running_process() {
        let dir = std::env::temp_dir().join(format!("nova-launch-run-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let runtime = dir.join("sleeper.sh");
        fs::write(&runtime, "#!/bin/sh\nsleep 30\n").unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).unwrap();
        let game = dir.join("Game.exe");
        fs::write(&game, b"MZ").unwrap();
        // Cancelación explícita.
        let registry = new_registry();
        let (tx, rx) = mpsc::channel();
        spawn_launch(
            LaunchSpec {
                launch_id: "l2".into(),
                game_path: game.clone(),
                runtime_executable: runtime.clone(),
                extra_args: vec![],
                prefix_dir: dir.join("p2"),
                timeout_secs: None,
            },
            &registry,
            Box::new(move |r| {
                let _ = tx.send(r);
            }),
        )
        .unwrap();
        thread::sleep(Duration::from_millis(250));
        assert!(request_stop(&registry, "l2"));
        let r = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(r.status, "cancelled");
        assert!(!request_stop(&registry, "l2"));
        // Timeout automático.
        let (tx2, rx2) = mpsc::channel();
        spawn_launch(
            LaunchSpec {
                launch_id: "l3".into(),
                game_path: game,
                runtime_executable: runtime,
                extra_args: vec![],
                prefix_dir: dir.join("p3"),
                timeout_secs: Some(1),
            },
            &registry,
            Box::new(move |r| {
                let _ = tx2.send(r);
            }),
        )
        .unwrap();
        let r = rx2.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(r.status, "timed_out");
        let _ = fs::remove_dir_all(&dir);
    }
}
