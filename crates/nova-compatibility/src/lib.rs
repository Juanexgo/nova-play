use chrono::Utc;
use nova_game_dna::GameDna;
use nova_hardware::HardwareProfile;
use nova_runtime::RuntimeInstallation;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompatibilityReport {
    #[serde(default)]
    pub id: String,
    pub game_name: String,
    pub game_path: String,
    #[serde(default)]
    pub game_dna_id: String,
    #[serde(default)]
    pub hardware_snapshot_id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub verdict: String,
    #[serde(default)]
    pub confidence: String,
    #[serde(default)]
    pub recommended_runtime: Option<Recommendation>,
    #[serde(default)]
    pub recommended_graphics_backend: Option<Recommendation>,
    #[serde(default)]
    pub recommended_profile: String,
    #[serde(default)]
    pub blockers: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub execution_tested: bool,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recommendation {
    pub value: String,
    pub reason: String,
    pub confidence: String,
}

pub fn generate(game_name: &str, game_path: &str, dna: &GameDna, hw: &HardwareProfile, runtimes: &[RuntimeInstallation]) -> CompatibilityReport {
    let mut blockers: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut evidence: Vec<String> = Vec::new();

    evidence.push(format!("Binary: {} {}", dna.binary.format, dna.binary.arch));
    evidence.push(format!("Engine: {} (confidence: {})", dna.engine.name, dna.engine.confidence));
    if !dna.graphics_apis.is_empty() {
        let apis: Vec<String> = dna.graphics_apis.iter().map(|a| format!("{} {}", a.api, a.version.clone().unwrap_or_default())).collect();
        evidence.push(format!("Graphics APIs detected: {}", apis.join(", ")));
    } else {
        evidence.push("No graphics API imports detected by heuristic scan".to_string());
    }
    evidence.push(format!("Host: {} / {} / {} cores / {} GB RAM", 
        hw.model_name.clone().unwrap_or_else(|| "Unknown Mac".into()),
        hw.cpu.arch,
        hw.cpu.cores_logical.unwrap_or(0),
        hw.memory.total_bytes / 1024 / 1024 / 1024
    ));
    evidence.push(format!("macOS {} ({})", hw.os.version, hw.os.build));
    evidence.push(format!("Runtimes detected: {}", runtimes.len()));

    // PE import evidence.
    if !dna.imports.is_empty() {
        let top_dlls: Vec<String> = dna.imports.iter().take(5).map(|e| e.dll.clone()).collect();
        evidence.push(format!("PE import DLLs (sample): {}", top_dlls.join(", ")));
        let total_funcs: usize = dna.imports.iter().map(|e| e.function_count).sum();
        evidence.push(format!("Total imported functions (sampled): {}", total_funcs));
    }

    // Launch hints evidence.
    if !dna.launch_hints.is_empty() {
        let hints: Vec<String> = dna.launch_hints.iter().take(5).map(|h| format!("{}={}", h.key, h.value)).collect();
        evidence.push(format!("Launch hints (sample): {}", hints.join("; ")));
    }

    // Arch checks
    if dna.binary.arch == "x86" {
        warnings.push("32-bit (x86) executable: compatibility on modern macOS is limited and depends on runtime support.".into());
    }
    if dna.binary.arch == "aarch64" {
        warnings.push("Windows ARM64 executable: very limited runtime support on macOS.".into());
        blockers.push("ARM64 Windows binary is not supported by common Wine/GPTK paths.".into());
    }
    if !dna.binary.is_pe {
        warnings.push("File does not appear to be a valid PE executable; analysis is low confidence.".into());
    }

    // DRM / anticheat signals
    for s in &dna.signals {
        if s.key == "anticheat" {
            blockers.push("Possible anti-cheat signal detected. Anti-cheat often prevents compatibility layers from working. Not bypassed by NOVA.".into());
        }
        if s.key == "drm" {
            warnings.push("Possible DRM signal detected. DRM may affect launch/activation; NOVA does not bypass DRM.".into());
        }
    }

    // Collect available backends from detected runtimes (static declaration).
    let available_backends: HashSet<String> = runtimes.iter()
        .flat_map(|r| r.graphics_backends.iter())
        .filter(|b| !b.is_empty() && b.as_str() != "unknown" && b.as_str() != "d3dmetal_maybe")
        .cloned()
        .collect();

    // Graphics backend recommendation
    let has_dx12 = dna.graphics_apis.iter().any(|a| a.api == "DirectX" && a.version.as_deref() == Some("12"));
    let has_dx11 = dna.graphics_apis.iter().any(|a| a.api == "DirectX" && a.version.as_deref() == Some("11"));
    let has_dx9 = dna.graphics_apis.iter().any(|a| a.api == "DirectX" && a.version.as_deref() == Some("9"));
    let has_vulkan = dna.graphics_apis.iter().any(|a| a.api == "Vulkan");

    let recommended_graphics_backend = if has_dx12 {
        if available_backends.contains("d3dmetal") || available_backends.contains("dxvk") {
            Some(Recommendation { value: "D3DMetal or DXVK (declared by detected runtime)".into(), reason: "DX12 detected; a detected runtime declares D3DMetal/DXVK. Not verified by execution.".into(), confidence: "medium".into() })
        } else {
            Some(Recommendation { value: "D3DMetal / vkd3d-proton (runtime-dependent)".into(), reason: "DX12 detected; requires a runtime with DX12 translation path. Not verified.".into(), confidence: "low".into() })
        }
    } else if has_dx11 {
        if available_backends.contains("dxvk") {
            Some(Recommendation { value: "DXVK (declared by detected runtime)".into(), reason: "DX11 detected; DXVK declared by a detected runtime. Not verified by execution.".into(), confidence: "medium".into() })
        } else if available_backends.contains("d3dmetal") {
            Some(Recommendation { value: "D3DMetal (declared by detected runtime)".into(), reason: "DX11 detected; D3DMetal declared by a detected runtime. Not verified by execution.".into(), confidence: "medium".into() })
        } else {
            Some(Recommendation { value: "DXVK or D3DMetal (runtime-dependent)".into(), reason: "DX11 detected; DXVK is commonly used, D3DMetal may be available in GPTK/CrossOver. Not verified.".into(), confidence: "low".into() })
        }
    } else if has_dx9 {
        if available_backends.contains("wined3d") {
            Some(Recommendation { value: "WineD3D (declared by detected runtime)".into(), reason: "DX9 detected; WineD3D declared by a detected runtime. Not verified by execution.".into(), confidence: "medium".into() })
        } else {
            Some(Recommendation { value: "WineD3D or DXVK".into(), reason: "DX9 detected; WineD3D/DXVK may be viable depending on title. Not verified.".into(), confidence: "low".into() })
        }
    } else if has_vulkan {
        Some(Recommendation { value: "MoltenVK / Vulkan-capable runtime".into(), reason: "Vulkan import detected; viability depends on MoltenVK/runtime support. Not verified.".into(), confidence: "low".into() })
    } else {
        None
    };

    // Runtime recommendation
    let recommended_runtime = if runtimes.is_empty() {
        warnings.push("No compatible runtime detected (Wine/CrossOver/GPTK/Whisky). NOVA cannot launch this game yet.".into());
        None
    } else {
        // Simple preference: crossover/gptk for dx11/12 on apple silicon, else wine
        let prefer = if has_dx12 || has_dx11 {
            runtimes.iter().find(|r| r.kind == "gptk" || r.kind == "crossover")
                .or_else(|| runtimes.iter().find(|r| r.kind == "wine"))
        } else {
            runtimes.iter().find(|r| r.kind == "wine")
                .or_else(|| runtimes.first())
        };
        prefer.map(|r| Recommendation {
            value: format!("{} ({})", r.name, r.kind),
            reason: "Selected based on detected runtime availability and game graphics API signals. No execution test performed.".into(),
            confidence: "low".into(),
        })
    };

    // Profile
    let recommended_profile = if hw.memory.total_bytes < 8 * 1024 * 1024 * 1024 {
        "Performance (low-memory host)".to_string()
    } else {
        "Balanced".to_string()
    };
    if hw.memory.total_bytes < 8 * 1024 * 1024 * 1024 {
        warnings.push("Host has less than 8GB memory; expect severe limitations for modern games.".into());
    }

    // Status
    let status = if !blockers.is_empty() {
        "Not Working (predicted)".to_string()
    } else if runtimes.is_empty() {
        "Unknown".to_string()
    } else if !dna.binary.is_pe {
        "Unknown".to_string()
    } else {
        "Experimental".to_string()
    };

    let verdict = if !blockers.is_empty() {
        "Diagnostic indicates likely blockers. Do not assume playability. Execution was not tested.".to_string()
    } else if runtimes.is_empty() {
        "Insufficient runtime environment. Install/configure a supported runtime, then re-run diagnostics. Execution was not tested.".to_string()
    } else {
        "Potentially runnable under a compatibility runtime based on static analysis only. Execution was not tested.".to_string()
    };

    let confidence = if dna.confidence_overall == "very_low" || !dna.binary.is_pe {
        "very_low".to_string()
    } else {
        "low".to_string()
    };

    warnings.push("No execution test performed. This is a static diagnostic, not a verified compatibility result.".into());

    CompatibilityReport {
        id: Uuid::new_v4().to_string(),
        game_name: game_name.to_string(),
        game_path: game_path.to_string(),
        game_dna_id: dna.id.clone(),
        hardware_snapshot_id: hw.id.clone(),
        status,
        verdict,
        confidence,
        recommended_runtime,
        recommended_graphics_backend,
        recommended_profile,
        blockers,
        warnings,
        evidence,
        execution_tested: false,
        created_at: Utc::now().to_rfc3339(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_game_dna::{BinaryInfo, EngineHint, ExecutableInfo, GameDna};
    use nova_hardware::{Capabilities, CpuInfo, DiskInfo, DisplayInfo, GpuInfo, HardwareProfile, MemoryInfo, OsInfo, PowerInfo, ThermalInfo};

    fn fake_hw() -> HardwareProfile {
        HardwareProfile {
            id: "hw1".into(), captured_at: "now".into(), model_name: Some("Mac".into()), model_identifier: Some("Mac16,1".into()),
            cpu: CpuInfo { brand: Some("Apple M4".into()), cores_physical: Some(10), cores_logical: Some(10), arch: "arm64".into() },
            gpu: GpuInfo { name: Some("Apple M4".into()), cores: Some(10), metal_family: Some("apple9".into()), vram_mb: None, source: "test".into() },
            memory: MemoryInfo { total_bytes: 16*1024*1024*1024, unified: true },
            os: OsInfo { name: "macOS".into(), version: "26.3".into(), build: "25D125".into() },
            display: DisplayInfo { width_px: Some(3000), height_px: Some(2000), scale: Some(2.0) },
            disk: DiskInfo { total_bytes: Some(1000), free_bytes: Some(500), mount: "/".into() },
            power: PowerInfo { on_ac: Some(true), battery_percent: Some(100), source: "test".into() },
            thermal: ThermalInfo { state: "unavailable".into(), source: "test".into(), confidence: "none".into() },
            capabilities: Capabilities { rosetta2_installed: true, metal_available: true, apple_silicon: true },
            evidence: vec![],
        }
    }

    fn fake_dna() -> GameDna {
        GameDna { id: "dna1".into(), schema_version: "1.0".into(),
            executable: ExecutableInfo { path: "/g/game.exe".into(), file_name: "game.exe".into(), sha256: "abc".into(), size_bytes: 100 },
            binary: BinaryInfo { format: "PE32+".into(), arch: "x86_64".into(), subsystem: "windows_gui".into(), is_pe: true },
            engine: EngineHint { name: "Unity".into(), confidence: "high".into(), evidence: vec!["UnityPlayer.dll".into()] },
            graphics_apis: vec![], dependencies: vec![], imports: vec![], config_files: vec![], launch_hints: vec![], signals: vec![], confidence_overall: "medium".into(), analyzed_at: "now".into()
        }
    }

    #[test]
    fn generates_report_without_runtimes() {
        let r = generate("game.exe", "/g/game.exe", &fake_dna(), &fake_hw(), &[]);
        assert_eq!(r.status, "Unknown");
        assert!(r.execution_tested == false);
        assert!(r.warnings.iter().any(|w| w.contains("No execution test performed")));
    }
}
