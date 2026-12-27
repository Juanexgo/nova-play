import SwiftUI
import AppKit

enum NavPage: String, CaseIterable, Identifiable {
    case home = "Home"
    case library = "Game Library"
    case runtimes = "Runtimes"
    case reports = "Reports"
    case lab = "AutoLab"
    case autopilot = "Autopilot"
    case intelligence = "Intelligence"
    case network = "Network"
    case settings = "Settings"
    var id: String { rawValue }
    var icon: String {
        switch self {
        case .home: return "macbook.gen2"
        case .library: return "gamecontroller"
        case .runtimes: return "shippingbox"
        case .reports: return "doc.text.magnifyingglass"
        case .lab: return "flask"
        case .autopilot: return "gauge.with.dots.needle.67percent"
        case .intelligence: return "sparkles"
        case .network: return "network"
        case .settings: return "gearshape"
        }
    }
}

@MainActor
final class AppModel: ObservableObject {
    let core = CoreClient()
    @Published var selectedPage: NavPage = .home
    @Published var hardware: JSONValue? = nil
    @Published var runtimes: JSONValue? = nil
    @Published var scanResult: JSONValue? = nil
    @Published var games: [GameItem] = []
    @Published var selectedGameID: String? = nil
    @Published var selectedReport: JSONValue? = nil
    @Published var reports: [ReportItem] = []
    @Published var status: String = "Ready"
    @Published var error: String? = nil
    @Published var loading = false
    @Published var scanPath: String = ""
    // AutoLab
    @Published var experiments: [JSONValue] = []
    @Published var selectedExperimentID: String? = nil
    @Published var lastComparison: JSONValue? = nil
    // Performance Autopilot
    @Published var pendingProposals: [JSONValue] = []
    @Published var optimizationRecords: [JSONValue] = []
    @Published var selectedReportForAnalysis: String? = nil
    @Published var selectedBaselineResultID: String? = nil
    // Intelligence (Phase 6)
    @Published var failureRules: [JSONValue] = []
    @Published var shaderCatalog: [JSONValue] = []
    @Published var providers: [JSONValue] = []
    @Published var failureClassifications: [JSONValue] = []
    @Published var shaderDiagnoses: [JSONValue] = []
    @Published var explanations: [JSONValue] = []
    @Published var lastFailureAnalysis: JSONValue? = nil
    @Published var lastShaderDiagnosis: JSONValue? = nil
    @Published var lastExplanation: JSONValue? = nil
    @Published var selectedReportForFailure: String? = nil
    @Published var selectedReportForExplanation: String? = nil
    @Published var selectedFailureForExplanation: String? = nil
    @Published var selectedShaderForExplanation: String? = nil
    @Published var selectedBenchmarkForExplanation: String? = nil
    @Published var selectedProviderID: String = "local-evidence"
    @Published var llmStatus: JSONValue? = nil
    @Published var llmModels: [JSONValue] = []
    @Published var selectedLlmModel: String = ""
    // Compatibility Network (Phase 7)
    @Published var passports: [JSONValue] = []
    @Published var communityProfiles: [JSONValue] = []
    @Published var trustedKeys: [JSONValue] = []
    @Published var lastExportedPassport: JSONValue? = nil
    @Published var lastImportedPassport: JSONValue? = nil
    @Published var lastImportedProfile: JSONValue? = nil
    // Launch / monitoring (M9)
    @Published var launches: [JSONValue] = []
    @Published var selectedRuntimeExecutable: String = ""
    @Published var launchBusy = false

    var selectedGame: GameItem? { games.first { $0.id == selectedGameID } }
    var selectedExperiment: JSONValue? {
        experiments.first { $0["id"]?.stringValue == selectedExperimentID }
    }

    func boot() async {
        loading = true; error = nil; status = "Starting nova-core..."
        do {
            try await core.start()
            let info = try await core.call(method: "core.getInfo")
            let ver = info["version"]?.stringValue ?? "?"
            status = "Core connected (v\(ver))"
            await refreshHardware()
            await refreshRuntimes()
            await refreshReports()
            await refreshExperiments()
            await refreshAutopilot()
            await refreshIntelligence()
            await refreshNetwork()
        } catch {
            self.error = error.localizedDescription
            status = "Core unavailable"
        }
        loading = false
    }

    func refreshHardware() async {
        do {
            status = "Detecting hardware..."
            let hw = try await core.call(method: "hardware.getProfile")
            hardware = hw
            status = "Hardware profile loaded"
        } catch { self.error = error.localizedDescription; status = "Hardware detection failed" }
    }

    func refreshRuntimes() async {
        do {
            status = "Discovering runtimes..."
            let r = try await core.call(method: "runtimes.discover")
            runtimes = r
            let detected = r["runtimes"]?.arrayValue?.compactMap { $0["path"]?.stringValue } ?? []
            if selectedRuntimeExecutable.isEmpty || !detected.contains(selectedRuntimeExecutable) {
                selectedRuntimeExecutable = detected.first ?? selectedRuntimeExecutable
            }
            status = "Runtimes scanned"
        } catch { self.error = error.localizedDescription; status = "Runtime discovery failed" }
    }

    func pickAndScanFolder() async {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.prompt = "Scan for Games"
        panel.message = "Select a folder containing Windows games (.exe)"
        if panel.runModal() == .OK, let url = panel.url {
            scanPath = url.path
            await scanFolder(path: url.path)
        }
    }

    func scanFolder(path: String) async {
        loading = true; error = nil; status = "Scanning \(path)..."
        do {
            let res = try await core.call(method: "games.scanFolder", params: ["path": path])
            scanResult = res
            if let arr = res["games"]?.arrayValue {
                games = arr.compactMap { g in
                    guard let obj = g.objectValue else { return nil }
                    let id = obj["id"]?.stringValue ?? UUID().uuidString
                    let name = obj["display_name"]?.stringValue ?? "Unknown"
                    let p = obj["path"]?.stringValue ?? ""
                    let size = obj["size_bytes"]?.doubleValue ?? 0
                    let fp = obj["fingerprint_sha256"]?.stringValue ?? ""
                    let dna = obj["dna"]
                    return GameItem(id: id, name: name, path: p, sizeBytes: size, fingerprint: fp, dna: dna)
                }
            }
            status = "Scan complete — \(games.count) game(s) found"
        } catch { self.error = error.localizedDescription; status = "Scan failed" }
        loading = false
    }

    func generateDiagnostic(for game: GameItem) async {
        guard let dna = game.dna else { error = "No Game DNA available for this item"; return }
        loading = true; error = nil; status = "Generating diagnostic for \(game.name)..."
        do {
            // Pass dna + game_id so the report is linked to the game in the library.
            let params: [String: Any] = [
                "game_id": game.id,
                "game_name": game.name,
                "game_path": game.path,
                "game_dna": try jsonObject(from: dna)
            ]
            let report = try await core.call(method: "diagnostics.generate", params: params)
            selectedReport = report
            status = "Diagnostic generated"
            await refreshReports()
            selectedPage = .reports
        } catch { self.error = error.localizedDescription; status = "Diagnostic failed" }
        loading = false
    }

    func refreshReports() async {
        do {
            let res = try await core.call(method: "reports.list")
            if let arr = res["reports"]?.arrayValue {
                reports = arr.compactMap { r in
                    guard let o = r.objectValue else { return nil }
                    return ReportItem(
                        id: o["id"]?.stringValue ?? UUID().uuidString,
                        gameId: o["game_id"]?.stringValue,
                        status: o["status"]?.stringValue ?? "Unknown",
                        confidence: o["confidence"]?.stringValue ?? "?",
                        gameName: o["game_name"]?.stringValue ?? "Unknown",
                        createdAt: o["created_at"]?.stringValue ?? "",
                        raw: r
                    )
                }
            }
            ensureAutopilotDefaults()
            ensureIntelligenceDefaults()
        } catch { /* non-fatal */ }
    }

    func jsonObject(from value: JSONValue) throws -> Any {
        let data = try JSONEncoder().encode(value)
        return try JSONSerialization.jsonObject(with: data)
    }
}

struct ContentView: View {
    @StateObject var model = AppModel()

    var body: some View {
        NavigationSplitView {
            List(NavPage.allCases, selection: $model.selectedPage) { page in
                Label(page.rawValue, systemImage: page.icon).tag(page)
            }
            .navigationSplitViewColumnWidth(min: 180, ideal: 200)
        } detail: {
            VStack(spacing: 0) {
                detail
                Divider()
                HStack {
                    if model.loading { ProgressView().controlSize(.small) }
                    Text(model.status).font(.caption).foregroundStyle(.secondary)
                    Spacer()
                    if let err = model.error {
                        Text(err).font(.caption).foregroundStyle(.red).lineLimit(1)
                    }
                }
                .padding(.horizontal).padding(.vertical, 8)
                .background(.bar)
            }
        }
        .frame(minWidth: 980, minHeight: 640)
        .task { await model.boot() }
    }

    @ViewBuilder
    var detail: some View {
        switch model.selectedPage {
        case .home: HomeView(model: model)
        case .library: LibraryView(model: model)
        case .runtimes: RuntimesView(model: model)
        case .reports: ReportsView(model: model)
        case .lab: AutoLabView(model: model)
        case .autopilot: AutopilotView(model: model)
        case .intelligence: IntelligenceView(model: model)
        case .network: NetworkView(model: model)
        case .settings: SettingsView(model: model)
        }
    }
}

struct HomeView: View {
    @ObservedObject var model: AppModel
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                HStack {
                    VStack(alignment: .leading) {
                        Text("NOVA PLAY").font(.largeTitle).bold()
                        Text("Intelligent Adaptive Gaming & Compatibility Platform")
                            .foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button("Refresh Hardware") { Task { await model.refreshHardware() } }
                }
                if let hw = model.hardware {
                    GroupBox("Hardware Profile (real)") {
                        Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 8) {
                            row("Model", hw["model_name"]?.stringValue ?? "Unknown")
                            row("Identifier", hw["model_identifier"]?.stringValue ?? "Unknown")
                            row("CPU", hw["cpu"]?["brand"]?.stringValue ?? "Unknown")
                            row("Arch", hw["cpu"]?["arch"]?.stringValue ?? "?")
                            row("Cores", "\(Int(hw["cpu"]?["cores_logical"]?.doubleValue ?? 0)) logical / \(Int(hw["cpu"]?["cores_physical"]?.doubleValue ?? 0)) physical")
                            row("Memory", bytes(hw["memory"]?["total_bytes"]?.doubleValue))
                            row("GPU", hw["gpu"]?["name"]?.stringValue ?? "Unknown")
                            row("Metal", hw["gpu"]?["metal_family"]?.stringValue ?? "Unknown")
                            row("macOS", "\(hw["os"]?["version"]?.stringValue ?? "?") (\(hw["os"]?["build"]?.stringValue ?? "?"))")
                            row("Disk free", bytes(hw["disk"]?["free_bytes"]?.doubleValue))
                            row("Power", (hw["power"]?["on_ac"]?.boolValue == true) ? "AC Power" : "Battery/Unknown")
                            row("Rosetta 2", (hw["capabilities"]?["rosetta2_installed"]?.boolValue == true) ? "Installed" : "Not detected")
                        }.padding(.top, 4)
                    }
                } else {
                    ContentUnavailableView("No hardware profile yet", systemImage: "cpu", description: Text("Connect to core to load real hardware data."))
                }

                GroupBox("Status") {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Games scanned: \(model.games.count)")
                        Text("Runtimes detected: \(model.runtimes?["runtimes"]?.arrayValue?.count ?? 0)")
                        Text("Reports: \(model.reports.count)")
                        Text("Experiments: \(model.experiments.count)  •  Optimization records: \(model.optimizationRecords.count)")
                        Text("Failure classifications: \(model.failureClassifications.count)  •  Shader diagnoses: \(model.shaderDiagnoses.count)  •  Explanations: \(model.explanations.count)")
                        Text("Benchmarks: only imported/measured data — never synthetic. Explanations: local deterministic provider. Execution tests: none")
                            .foregroundStyle(.secondary)
                    }.frame(maxWidth: .infinity, alignment: .leading)
                }
            }.padding()
        }
    }

    func row(_ label: String, _ value: String) -> some View {
        GridRow {
            Text(label).foregroundStyle(.secondary)
            Text(value).textSelection(.enabled)
        }
    }
}

struct LibraryView: View {
    @ObservedObject var model: AppModel
    var body: some View {
        HSplitView {
            VStack(alignment: .leading) {
                HStack {
                    Text("Game Library").font(.title2).bold()
                    Spacer()
                    Button("Scan Folder...") { Task { await model.pickAndScanFolder() } }
                }.padding([.horizontal, .top])
                if !model.scanPath.isEmpty {
                    Text("Root: \(model.scanPath)").font(.caption).foregroundStyle(.secondary).padding(.horizontal)
                }
                List(model.games, selection: $model.selectedGameID) { g in
                    VStack(alignment: .leading) {
                        Text(g.name).font(.headline)
                        Text(g.path).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }.tag(g.id)
                }
            }.frame(minWidth: 350)

            Group {
                if let game = model.selectedGame {
                    GameDetailView(model: model, game: game)
                } else {
                    ContentUnavailableView("Select a game", systemImage: "gamecontroller", description: Text("Scan a folder to discover Windows .exe files."))
                }
            }.frame(minWidth: 420)
        }
    }
}

struct GameDetailView: View {
    @ObservedObject var model: AppModel
    let game: GameItem
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                Text(game.name).font(.title2).bold()
                Text(game.path).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
                HStack {
                    Button("Generate Diagnostic") { Task { await model.generateDiagnostic(for: game) } }
                        .buttonStyle(.borderedProminent)
                    Text("Static analysis only — no execution")
                        .font(.caption).foregroundStyle(.secondary)
                }
                GroupBox("File") {
                    Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 6) {
                        GridRow { Text("Size").foregroundStyle(.secondary); Text(bytes(game.sizeBytes)) }
                        GridRow { Text("SHA-256").foregroundStyle(.secondary); Text(game.fingerprint).font(.system(.caption, design: .monospaced)).textSelection(.enabled) }
                    }.frame(maxWidth: .infinity, alignment: .leading)
                }
                if let dna = game.dna {
                    GroupBox("Game DNA (initial)") {
                        VStack(alignment: .leading, spacing: 8) {
                            dnaRow("Format", dna["binary"]?["format"]?.stringValue)
                            dnaRow("Arch", dna["binary"]?["arch"]?.stringValue)
                            dnaRow("Subsystem", dna["binary"]?["subsystem"]?.stringValue)
                            dnaRow("Engine", dna["engine"]?["name"]?.stringValue)
                            dnaRow("Engine confidence", dna["engine"]?["confidence"]?.stringValue)
                            dnaRow("Overall confidence", dna["confidence_overall"]?.stringValue)
                            if let apis = dna["graphics_apis"]?.arrayValue, !apis.isEmpty {
                                Text("Graphics APIs").font(.caption).foregroundStyle(.secondary)
                                ForEach(Array(apis.enumerated()), id: \.offset) { _, api in
                                    Text("• \(api["api"]?.stringValue ?? "?") \(api["version"]?.stringValue ?? "") (\(api["confidence"]?.stringValue ?? "?"))")
                                        .font(.system(.body, design: .monospaced))
                                }
                            }
                            if let deps = dna["dependencies"]?.arrayValue, !deps.isEmpty {
                                Text("Dependencies (signals)").font(.caption).foregroundStyle(.secondary)
                                ForEach(Array(deps.prefix(20).enumerated()), id: \.offset) { _, d in
                                    Text("• \(d["name"]?.stringValue ?? "?") [\(d["kind"]?.stringValue ?? "?")]")
                                        .font(.system(.caption, design: .monospaced))
                                }
                            }
                            if let signals = dna["signals"]?.arrayValue, !signals.isEmpty {
                                Text("Signals").font(.caption).foregroundStyle(.secondary)
                                ForEach(Array(signals.enumerated()), id: \.offset) { _, s in
                                    Text("• \(s["key"]?.stringValue ?? "?"): \(s["value"]?.stringValue ?? "?") (\(s["confidence"]?.stringValue ?? "?"))")
                                        .font(.caption)
                                }
                            }
                            if let imports = dna["imports"]?.arrayValue, !imports.isEmpty {
                                Text("PE Import DLLs (sample)").font(.caption).foregroundStyle(.secondary)
                                ForEach(Array(imports.prefix(10).enumerated()), id: \.offset) { _, imp in
                                    let dll = imp["dll"]?.stringValue ?? "?"
                                    let count = imp["function_count"]?.doubleValue ?? 0
                                    Text("• \(dll) (\(Int(count)) imported functions)")
                                        .font(.system(.caption, design: .monospaced))
                                }
                            }
                            if let hints = dna["launch_hints"]?.arrayValue, !hints.isEmpty {
                                Text("Launch hints").font(.caption).foregroundStyle(.secondary)
                                ForEach(Array(hints.prefix(10).enumerated()), id: \.offset) { _, h in
                                    Text("• \(h["key"]?.stringValue ?? "?") = \(h["value"]?.stringValue ?? "?")")
                                        .font(.system(.caption, design: .monospaced))
                                }
                            }
                            if let cfgs = dna["config_files"]?.arrayValue, !cfgs.isEmpty {
                                Text("Config files").font(.caption).foregroundStyle(.secondary)
                                ForEach(Array(cfgs.prefix(10).enumerated()), id: \.offset) { _, c in
                                    Text("• \(c["kind"]?.stringValue ?? "?") — \(c["path"]?.stringValue ?? "")")
                                        .font(.system(.caption, design: .monospaced))
                                }
                            }
                        }.frame(maxWidth: .infinity, alignment: .leading)
                    }
                    GroupBox("Raw DNA (JSON)") {
                        ScrollView(.horizontal) {
                            Text(dna.prettyPrinted())
                                .font(.system(.caption, design: .monospaced))
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                } else {
                    Text("No DNA available for this item.").foregroundStyle(.secondary)
                }

                GroupBox("Launch (controlled, real process)") {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("Runs the selected user-installed runtime executable with this game's .exe as argument. No shell, no download, no system changes. Uses a per-game Wine prefix under NOVA's data folder. Real exit/CPU/RAM/log tail are recorded; in-app GPU frame capture is not implemented.")
                            .font(.caption).foregroundStyle(.secondary)
                        let runtimes = model.availableRuntimeExecutables()
                        if runtimes.isEmpty {
                            Text("No runtime executable detected. Install Wine/CrossOver/GPTK yourself and press Discover Runtimes.")
                                .font(.caption).foregroundStyle(.orange)
                        } else {
                            Picker("Runtime executable", selection: $model.selectedRuntimeExecutable) {
                                Text("Select...").tag("")
                                ForEach(runtimes, id: \.self) { p in
                                    Text(p).tag(p)
                                }
                            }
                        }
                        HStack {
                            Button("Launch with runtime") {
                                Task { await model.startLaunch(game: game) }
                            }
                            .buttonStyle(.borderedProminent)
                            .disabled(model.launchBusy || model.selectedRuntimeExecutable.isEmpty)
                            Button("Refresh launches") { Task { await model.refreshLaunches(gameID: game.id) } }
                        }
                        let gameLaunches = model.launches.filter { $0["game_id"]?.stringValue == game.id }
                        if gameLaunches.isEmpty {
                            Text("No launches recorded for this game yet.")
                                .font(.caption).foregroundStyle(.secondary)
                        } else {
                            ForEach(Array(gameLaunches.prefix(5).enumerated()), id: \.offset) { _, l in
                                VStack(alignment: .leading, spacing: 3) {
                                    HStack {
                                        Text(l["status"]?.stringValue ?? "?").font(.caption).bold()
                                        Spacer()
                                        if l["status"]?.stringValue == "running" {
                                            Button("Stop") {
                                                let id = l["id"]?.stringValue ?? ""
                                                Task { await model.stopLaunch(id: id, gameID: game.id) }
                                            }.font(.caption)
                                        }
                                        Button("Refresh") {
                                            let id = l["id"]?.stringValue ?? ""
                                            Task { await model.refreshLaunchStatus(id: id, gameID: game.id) }
                                        }.font(.caption)
                                    }
                                    Text("id: \(String((l["id"]?.stringValue ?? "").prefix(8)))  pid: \(l["pid"]?.doubleValue.map { String(Int($0)) } ?? "-")  exit: \(l["exit_code"]?.doubleValue.map { String(Int($0)) } ?? "-")  signal: \(l["signal"]?.doubleValue.map { String(Int($0)) } ?? "-")")
                                        .font(.caption2).foregroundStyle(.secondary)
                                    Text("duration: \(l["duration_ms"]?.doubleValue.map { String(Int($0)) + " ms" } ?? "-")  peak RSS: \(bytes(l["peak_rss_bytes"]?.doubleValue))  avg CPU: \(l["avg_cpu_percent"]?.doubleValue.map { String(format: "%.1f%%", $0) } ?? "-")  samples: \(l["samples"]?.doubleValue.map { String(Int($0)) } ?? "0")")
                                        .font(.caption2).foregroundStyle(.secondary)
                                    if let err = l["error"]?.stringValue, !err.isEmpty {
                                        Text("error: \(err)").font(.caption2).foregroundStyle(.red).lineLimit(3)
                                    }
                                    if let tail = l["stderr_tail"]?.stringValue, !tail.isEmpty {
                                        DisclosureGroup("stderr tail") {
                                            Text(tail).font(.system(.caption2, design: .monospaced)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                                        }
                                    }
                                    if let tail = l["stdout_tail"]?.stringValue, !tail.isEmpty {
                                        DisclosureGroup("stdout tail") {
                                            Text(tail).font(.system(.caption2, design: .monospaced)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                                        }
                                    }
                                }
                                .padding(6)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(.quaternary.opacity(0.25))
                                .clipShape(RoundedRectangle(cornerRadius: 6))
                            }
                        }
                    }
                    .padding(.top, 4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }

                // Diagnósticos previos vinculados a este juego
                let gameReports = model.reports.filter { $0.gameId == game.id }
                if !gameReports.isEmpty {
                    GroupBox("Diagnósticos previos para este juego") {
                        VStack(alignment: .leading, spacing: 8) {
                            ForEach(Array(gameReports.enumerated()), id: \.offset) { _, r in
                                VStack(alignment: .leading, spacing: 4) {
                                    HStack {
                                        Text(r.status).font(.caption).bold()
                                        Spacer()
                                        Text("confidence: \(r.confidence)").font(.caption2).foregroundStyle(.secondary)
                                    }
                                    Text(r.createdAt).font(.caption2).foregroundStyle(.secondary)
                                    Button("Ver reporte") {
                                        model.selectedReport = r.raw
                                        model.selectedPage = .reports
                                    }
                                    .font(.caption)
                                    .buttonStyle(.plain)
                                }
                                .padding(.vertical, 4)
                                .background(.quaternary.opacity(0.3))
                                .cornerRadius(6)
                            }
                        }.frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }.padding()
        }
        .task(id: game.id) {
            if model.selectedRuntimeExecutable.isEmpty {
                model.selectedRuntimeExecutable = model.availableRuntimeExecutables().first ?? ""
            }
            await model.refreshLaunches(gameID: game.id)
        }
    }

    func dnaRow(_ k: String, _ v: String?) -> some View {
        HStack { Text(k).foregroundStyle(.secondary).frame(width: 140, alignment: .leading); Text(v ?? "Unknown").textSelection(.enabled) }
    }
}

struct RuntimesView: View {
    @ObservedObject var model: AppModel
    var body: some View {
        VStack(alignment: .leading) {
            HStack {
                Text("Runtime Manager").font(.title2).bold()
                Spacer()
                Button("Discover Runtimes") { Task { await model.refreshRuntimes() } }
            }.padding()
            if let runtimes = model.runtimes?["runtimes"]?.arrayValue {
                if runtimes.isEmpty {
                    ContentUnavailableView("No runtimes detected", systemImage: "shippingbox", description: Text("NOVA checked common locations for Wine/CrossOver/GPTK/Whisky. Install a user-licensed runtime yourself; NOVA never downloads or bundles runtimes."))
                        .padding()
                } else {
                    List(runtimes.indices, id: \.self) { i in
                        let r = runtimes[i]
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text(r["name"]?.stringValue ?? "Unknown").font(.headline)
                                Spacer()
                                Text(r["kind"]?.stringValue ?? "").font(.caption).padding(.horizontal, 8).padding(.vertical, 2).background(.quaternary).clipShape(Capsule())
                            }
                            Text(r["path"]?.stringValue ?? "").font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
                            Text("Version: \(r["version"]?.stringValue ?? "unknown")  •  Confidence: \(r["confidence"]?.stringValue ?? "?")")
                                .font(.caption).foregroundStyle(.secondary)
                            if let lic = r["license"]?.stringValue, !lic.isEmpty {
                                Text("License: \(lic)").font(.caption2).foregroundStyle(.secondary)
                            }
                            if let redist = r["redistribution"]?.stringValue, !redist.isEmpty {
                                Text("Redistribution: \(redist)").font(.caption2).foregroundStyle(.secondary)
                            }
                        }.padding(.vertical, 4)
                    }
                }
                if let checked = model.runtimes?["checked"]?.arrayValue {
                    GroupBox("Checked locations") {
                        ScrollView { VStack(alignment: .leading) {
                            ForEach(Array(checked.enumerated()), id: \.offset) { _, c in
                                Text(c.stringValue ?? "").font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary)
                            }
                        }.frame(maxWidth: .infinity, alignment: .leading) }
                        .frame(maxHeight: 120)
                    }.padding()
                }
            } else {
                ContentUnavailableView("No runtime scan yet", systemImage: "shippingbox", description: Text("Run discovery to detect installed runtimes."))
            }
        }
    }
}

struct ReportsView: View {
    @ObservedObject var model: AppModel
    var body: some View {
        HSplitView {
            VStack(alignment: .leading) {
                HStack { Text("Compatibility Reports").font(.title2).bold(); Spacer(); Button("Refresh") { Task { await model.refreshReports() } } }
                    .padding()
                List(model.reports, selection: Binding(
                    get: { model.selectedReport?["id"]?.stringValue },
                    set: { id in model.selectedReport = model.reports.first(where: { $0.id == id })?.raw }
                )) { r in
                    VStack(alignment: .leading) {
                        Text(r.gameName).font(.headline)
                        HStack {
                            Text(r.status).font(.caption)
                            Text("•").foregroundStyle(.secondary)
                            Text("confidence: \(r.confidence)").font(.caption).foregroundStyle(.secondary)
                        }
                    }.tag(r.id)
                }
            }.frame(minWidth: 320)

            Group {
                if let r = model.selectedReport {
                    ReportDetailView(report: r)
                } else {
                    ContentUnavailableView("No report selected", systemImage: "doc.text", description: Text("Generate a diagnostic from a scanned game."))
                }
            }
        }
    }
}

struct ReportDetailView: View {
    let report: JSONValue
    @State private var exportMessage: String? = nil
    @State private var showExport = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Text(report["game_name"]?.stringValue ?? "Diagnostic Report").font(.title2).bold()
                    Spacer()
                    Button("Exportar JSON...") { Task { await exportReport() } }
                        .buttonStyle(.bordered)
                        .disabled(report.objectValue == nil)
                }
                HStack {
                    badge("Status: \(report["status"]?.stringValue ?? "Unknown")")
                    badge("Confidence: \(report["confidence"]?.stringValue ?? "?")")
                    badge(report["execution_tested"]?.boolValue == true ? "Execution tested" : "Not execution-tested")
                }
                if let exportMessage {
                    Text(exportMessage)
                        .font(.caption)
                        .foregroundStyle(.green)
                }
                GroupBox("Verdict") {
                    Text(report["verdict"]?.stringValue ?? "").frame(maxWidth: .infinity, alignment: .leading)
                }
                if let rec = report["recommended_runtime"] {
                    GroupBox("Recommended Runtime") {
                        VStack(alignment: .leading) {
                            Text(rec["value"]?.stringValue ?? "None").bold()
                            Text(rec["reason"]?.stringValue ?? "").foregroundStyle(.secondary)
                        }.frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                if let rec = report["recommended_graphics_backend"] {
                    GroupBox("Recommended Graphics Backend") {
                        VStack(alignment: .leading) {
                            Text(rec["value"]?.stringValue ?? "None").bold()
                            Text(rec["reason"]?.stringValue ?? "").foregroundStyle(.secondary)
                        }.frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                if let blockers = report["blockers"]?.arrayValue, !blockers.isEmpty {
                    GroupBox("Blockers") {
                        VStack(alignment: .leading, spacing: 6) {
                            ForEach(Array(blockers.enumerated()), id: \.offset) { _, b in Text("• \(b.stringValue ?? "")") }
                        }.frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                if let warnings = report["warnings"]?.arrayValue, !warnings.isEmpty {
                    GroupBox("Warnings") {
                        VStack(alignment: .leading, spacing: 6) {
                            ForEach(Array(warnings.enumerated()), id: \.offset) { _, w in Text("• \(w.stringValue ?? "")").foregroundStyle(.secondary) }
                        }.frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                if let evidence = report["evidence"]?.arrayValue, !evidence.isEmpty {
                    GroupBox("Evidence") {
                        VStack(alignment: .leading, spacing: 6) {
                            ForEach(Array(evidence.enumerated()), id: \.offset) { _, e in Text("• \(e.stringValue ?? "")").font(.caption) }
                        }.frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                GroupBox("Raw Report (JSON)") {
                    ScrollView(.horizontal) {
                        Text(report.prettyPrinted())
                            .font(.system(.caption, design: .monospaced))
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }.padding()
        }
    }

    @MainActor
    func exportReport() async {
        guard let dict = report.objectValue else { return }
        do {
            let data = try JSONSerialization.data(withJSONObject: dict, options: [.prettyPrinted, .sortedKeys])
            let panel = NSSavePanel()
            panel.allowedContentTypes = [.json]
            panel.nameFieldStringValue = "NOVA-Report-\(report["id"]?.stringValue ?? "report").json"
            panel.prompt = "Guardar"
            let result = await withCheckedContinuation { cont in
                panel.begin { response in
                    cont.resume(returning: response)
                }
            }
            if result == .OK, let url = panel.url {
                try data.write(to: url, options: .atomic)
                exportMessage = "Exportado en \(url.path)"
            }
        } catch {
            exportMessage = "Error al exportar: \(error.localizedDescription)"
        }
    }

    func badge(_ text: String) -> some View {
        Text(text).font(.caption).padding(.horizontal, 8).padding(.vertical, 4).background(.quaternary).clipShape(Capsule())
    }
}

struct SettingsView: View {
    @ObservedObject var model: AppModel
    var body: some View {
        Form {
            Section("NOVA PLAY") {
                LabeledContent("Version", value: "0.5.0 (Ollama + launch monitor + frame logs)")
                LabeledContent("Mode", value: "Local-first / Evidence-driven")
                LabeledContent("Core", value: model.status)
            }
            Section("Paths") {
                LabeledContent("Core binary", value: CoreClient.resolveCorePath())
                LabeledContent("DB (default)", value: NSHomeDirectory() + "/Library/Application Support/NovaPlay/nova-play.db")
            }
            Section("Safety") {
                Text("NOVA PLAY does not disable SIP/Gatekeeper, does not bypass DRM/anti-cheat, does not modify system settings, and does not execute AI-generated shell commands.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            Section("Limitations") {
                Text("NOVA can launch a game through a user-installed runtime (Wine/CrossOver/GPTK) with a controlled prefix and real process/resource/log monitoring; no runtime is bundled/downloaded and real Wine validation depends on the runtime installed by the user. NOVA does not capture in-app GPU frames yet; AutoLab accepts imported real benchmark JSON and real frame-time logs (PresentMon/NOVA CSV) and computes FPS/1%/0.1%/stutter locally. Performance Autopilot records reversible proposals without modifying system settings. Intelligence uses a deterministic evidence-bound provider by default; optional local LLM works only with a loopback Ollama/OpenAI-compatible server you run (no cloud). Compatibility Network exchanges signed/sealed JSON files manually; no sync server, no telemetry.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped)
        .padding()
    }
}


extension AppModel {
    func refreshLaunches(gameID: String? = nil) async {
        do {
            var params: [String: Any] = [:]
            if let gameID { params["game_id"] = gameID }
            let res = try await core.call(method: "launch.list", params: params)
            launches = res["launches"]?.arrayValue ?? []
        } catch {
            self.error = error.localizedDescription
        }
    }

    func startLaunch(game: GameItem) async {
        error = nil
        let runtime = selectedRuntimeExecutable.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !runtime.isEmpty else {
            error = "Select an installed runtime executable first (Runtimes page shows detected ones)."
            status = "Launch failed"
            return
        }
        launchBusy = true
        status = "Launching \(game.name)..."
        do {
            let params: [String: Any] = [
                "game_id": game.id,
                "runtime_executable": runtime,
                "runtime_kind": "wine"
            ]
            let res = try await core.call(method: "launch.start", params: params)
            let id = res["launch"]?["id"]?.stringValue ?? "?"
            status = "Launch started (\(id.prefix(8))) — monitor below"
            await refreshLaunches(gameID: game.id)
        } catch {
            self.error = error.localizedDescription
            status = "Launch failed"
        }
        launchBusy = false
    }

    func stopLaunch(id: String, gameID: String) async {
        error = nil
        do {
            _ = try await core.call(method: "launch.stop", params: ["id": id])
            status = "Stop requested"
            // Give the monitor a moment to record the final state.
            try? await Task.sleep(nanoseconds: 700_000_000)
            await refreshLaunches(gameID: gameID)
        } catch {
            self.error = error.localizedDescription
            status = "Stop failed"
        }
    }

    func refreshLaunchStatus(id: String, gameID: String) async {
        do {
            _ = try await core.call(method: "launch.status", params: ["id": id])
            await refreshLaunches(gameID: gameID)
        } catch {
            self.error = error.localizedDescription
        }
    }

    func availableRuntimeExecutables() -> [String] {
        let arr = runtimes?["runtimes"]?.arrayValue ?? []
        return arr.compactMap { $0["path"]?.stringValue }.filter { !$0.isEmpty }
    }
}

func bytes(_ value: Double?) -> String {
    guard let value, value > 0 else { return "Unknown" }
    let gb = value / 1024 / 1024 / 1024
    if gb >= 1 { return String(format: "%.1f GB", gb) }
    let mb = value / 1024 / 1024
    return String(format: "%.0f MB", mb)
}
