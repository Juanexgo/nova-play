use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::process::Command;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub id: String,
    pub captured_at: String,
    pub model_name: Option<String>,
    pub model_identifier: Option<String>,
    pub cpu: CpuInfo,
    pub gpu: GpuInfo,
    pub memory: MemoryInfo,
    pub os: OsInfo,
    pub display: DisplayInfo,
    pub disk: DiskInfo,
    pub power: PowerInfo,
    pub thermal: ThermalInfo,
    pub capabilities: Capabilities,
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuInfo {
    pub brand: Option<String>,
    pub cores_physical: Option<u32>,
    pub cores_logical: Option<u32>,
    pub arch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: Option<String>,
    pub cores: Option<u32>,
    pub metal_family: Option<String>,
    pub vram_mb: Option<u64>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryInfo {
    pub total_bytes: u64,
    pub unified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OsInfo {
    pub name: String,
    pub version: String,
    pub build: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub width_px: Option<u32>,
    pub height_px: Option<u32>,
    pub scale: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskInfo {
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    pub mount: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerInfo {
    pub on_ac: Option<bool>,
    pub battery_percent: Option<u32>,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThermalInfo {
    pub state: String,
    pub source: String,
    pub confidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Capabilities {
    pub rosetta2_installed: bool,
    pub metal_available: bool,
    pub apple_silicon: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub field: String,
    pub source: String,
    pub confidence: String,
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn sysctl(key: &str) -> Option<String> {
    run("/usr/sbin/sysctl", &["-n", key]).or_else(|| run("sysctl", &["-n", key]))
}

fn sw_vers(flag: &str) -> Option<String> {
    run("/usr/bin/sw_vers", &[flag]).or_else(|| run("sw_vers", &[flag]))
}

fn parse_system_profiler_json(datatype: &str) -> Option<Value> {
    let out = run("/usr/sbin/system_profiler", &[datatype, "-json"])
        .or_else(|| run("system_profiler", &[datatype, "-json"]))?;
    serde_json::from_str(&out).ok()
}

fn parse_u64(s: &str) -> Option<u64> {
    s.trim().parse::<u64>().ok()
}

fn parse_u32(s: &str) -> Option<u32> {
    s.trim().parse::<u32>().ok()
}

fn detect_rosetta() -> bool {
    // /usr/libexec/rosetta/oahd exists on systems with Rosetta installed
    std::path::Path::new("/usr/libexec/rosetta/oahd").exists()
        || std::path::Path::new("/Library/Apple/usr/libexec/oahd").exists()
}

fn detect_power() -> PowerInfo {
    let out = run("/usr/bin/pmset", &["-g", "batt"]).unwrap_or_default();
    let on_ac = if out.contains("AC Power") {
        Some(true)
    } else if out.contains("Battery Power") {
        Some(false)
    } else {
        None
    };
    // look for "NN%;" pattern
    let mut battery_percent: Option<u32> = None;
    for token in out.split_whitespace() {
        if let Some(num) = token.strip_suffix("%;").or_else(|| token.strip_suffix('%')) {
            if let Ok(v) = num.parse::<u32>() {
                if v <= 100 {
                    battery_percent = Some(v);
                    break;
                }
            }
        }
    }
    PowerInfo { on_ac, battery_percent, source: "pmset".to_string() }
}

fn detect_disk() -> DiskInfo {
    let mount = "/".to_string();
    let out = run("/bin/df", &["-k", "/"]).unwrap_or_default();
    // Filesystem 1024-blocks Used Available Capacity iused ifree %iused Mounted
    let mut total_bytes = None;
    let mut free_bytes = None;
    if let Some(line) = out.lines().nth(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 4 {
            total_bytes = parts[1].parse::<u64>().ok().map(|k| k * 1024);
            free_bytes = parts[3].parse::<u64>().ok().map(|k| k * 1024);
        }
    }
    DiskInfo { total_bytes, free_bytes, mount }
}

fn detect_display() -> DisplayInfo {
    let sp = parse_system_profiler_json("SPDisplaysDataType");
    let mut width_px = None;
    let mut height_px = None;
    let mut scale = None;
    if let Some(v) = sp {
        // Walk displays to find main resolution
        if let Some(items) = v.get("SPDisplaysDataType").and_then(|x| x.as_array()) {
            for gpu in items {
                if let Some(ndrvs) = gpu.get("spdisplays_ndrvs").and_then(|x| x.as_array()) {
                    for d in ndrvs {
                        // e.g. "_spdisplays_resolution": "3024 x 1964 (Retina)"
                        if let Some(res) = d.get("_spdisplays_resolution").and_then(|x| x.as_str()) {
                            let parts: Vec<&str> = res.split_whitespace().collect();
                            if parts.len() >= 3 {
                                width_px = parts[0].parse().ok();
                                height_px = parts[2].parse().ok();
                            }
                            if res.to_lowercase().contains("retina") {
                                scale = Some(2.0);
                            } else {
                                scale = Some(1.0);
                            }
                            return DisplayInfo { width_px, height_px, scale };
                        }
                    }
                }
            }
        }
    }
    DisplayInfo { width_px, height_px, scale }
}

fn detect_gpu() -> GpuInfo {
    let sp = parse_system_profiler_json("SPDisplaysDataType");
    let mut name = None;
    let mut cores = None;
    let mut metal_family = None;
    let mut vram_mb = None;
    if let Some(v) = &sp {
        if let Some(items) = v.get("SPDisplaysDataType").and_then(|x| x.as_array()) {
            if let Some(gpu) = items.first() {
                name = gpu.get("sppci_model").and_then(|x| x.as_str()).map(|s| s.to_string())
                    .or_else(|| gpu.get("_name").and_then(|x| x.as_str()).map(|s| s.to_string()));
                cores = gpu.get("sppci_cores").and_then(|x| x.as_str()).and_then(parse_u32)
                    .or_else(|| gpu.get("spdisplays_gpu_cores").and_then(|x| x.as_str()).and_then(parse_u32));
                // Metal support / family
                metal_family = gpu.get("spdisplays_metal_support").and_then(|x| x.as_str()).map(|s| s.to_string())
                    .or_else(|| gpu.get("spdisplays_mtlgpufamilysupport").and_then(|x| x.as_str()).map(|s| s.to_string()));
                // VRAM may be "1536 MB" or not present on unified memory
                if let Some(vram) = gpu.get("spdisplays_vram").and_then(|x| x.as_str()) {
                    let num = vram.split_whitespace().next().unwrap_or("");
                    vram_mb = num.parse::<u64>().ok();
                }
            }
        }
    }
    GpuInfo {
        name,
        cores,
        metal_family,
        vram_mb,
        source: "system_profiler:SPDisplaysDataType".to_string(),
    }
}

fn detect_hardware_model() -> (Option<String>, Option<String>) {
    let sp = parse_system_profiler_json("SPHardwareDataType");
    let mut model_name = None;
    let mut model_identifier = None;
    if let Some(v) = sp {
        if let Some(items) = v.get("SPHardwareDataType").and_then(|x| x.as_array()) {
            if let Some(hw) = items.first() {
                model_name = hw.get("machine_name").and_then(|x| x.as_str()).map(|s| s.to_string());
                model_identifier = hw.get("machine_model").and_then(|x| x.as_str()).map(|s| s.to_string());
                // chip_type sometimes useful for name
                if model_name.is_none() {
                    model_name = hw.get("chip_type").and_then(|x| x.as_str()).map(|s| s.to_string());
                }
            }
        }
    }
    (model_name, model_identifier)
}

pub fn collect() -> HardwareProfile {
    let arch = sysctl("hw.optional.arm64")
        .and_then(|v| if v.trim() == "1" { Some("arm64".to_string()) } else { None })
        .or_else(|| run("/usr/bin/uname", &["-m"]))
        .unwrap_or_else(|| std::env::consts::ARCH.to_string());

    let cpu_brand = sysctl("machdep.cpu.brand_string")
        .or_else(|| sysctl("hw.model"));
    let cores_physical = sysctl("hw.physicalcpu").and_then(|s| parse_u32(&s));
    let cores_logical = sysctl("hw.logicalcpu").and_then(|s| parse_u32(&s));
    let mem_bytes = sysctl("hw.memsize").and_then(|s| parse_u64(&s)).unwrap_or(0);

    let (model_name, model_identifier) = detect_hardware_model();
    let gpu = detect_gpu();
    let display = detect_display();
    let disk = detect_disk();
    let power = detect_power();

    let os_name = sw_vers("-productName").unwrap_or_else(|| "macOS".to_string());
    let os_version = sw_vers("-productVersion").unwrap_or_else(|| "unknown".to_string());
    let os_build = sw_vers("-buildVersion").unwrap_or_else(|| "unknown".to_string());

    let apple_silicon = arch == "arm64";
    let rosetta2 = detect_rosetta();
    let metal_available = gpu.metal_family.is_some() || apple_silicon;

    let mut evidence = Vec::new();
    evidence.push(Evidence { field: "cpu.brand".into(), source: "sysctl".into(), confidence: "high".into() });
    evidence.push(Evidence { field: "memory.total_bytes".into(), source: "sysctl.hw.memsize".into(), confidence: "high".into() });
    evidence.push(Evidence { field: "gpu".into(), source: "system_profiler.SPDisplaysDataType".into(), confidence: "medium".into() });
    evidence.push(Evidence { field: "os".into(), source: "sw_vers".into(), confidence: "high".into() });
    evidence.push(Evidence { field: "disk".into(), source: "df".into(), confidence: "high".into() });
    evidence.push(Evidence { field: "power".into(), source: "pmset".into(), confidence: "medium".into() });

    HardwareProfile {
        id: Uuid::new_v4().to_string(),
        captured_at: Utc::now().to_rfc3339(),
        model_name,
        model_identifier,
        cpu: CpuInfo { brand: cpu_brand, cores_physical, cores_logical, arch: arch.clone() },
        gpu,
        memory: MemoryInfo { total_bytes: mem_bytes, unified: apple_silicon },
        os: OsInfo { name: os_name, version: os_version, build: os_build },
        display,
        disk,
        power,
        thermal: ThermalInfo {
            state: "unavailable".to_string(),
            source: "no_supported_public_api_in_mvp".to_string(),
            confidence: "none".to_string(),
        },
        capabilities: Capabilities { rosetta2_installed: rosetta2, metal_available, apple_silicon },
        evidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_profile() {
        let p = collect();
        assert!(!p.id.is_empty());
        assert!(!p.os.version.is_empty());
        assert!(!p.cpu.arch.is_empty());
        // on any modern mac this should be > 0
        assert!(p.memory.total_bytes > 0);
    }
}
