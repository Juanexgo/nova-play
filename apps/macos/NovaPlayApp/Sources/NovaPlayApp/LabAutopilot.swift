import SwiftUI
import AppKit
import UniformTypeIdentifiers

struct BenchmarkPick: Identifiable {
    let id: String
    let label: String
    let result: JSONValue
    let experimentId: String
}

@MainActor
func pickJSONFile(message: String) -> URL? {
    let panel = NSOpenPanel()
    panel.canChooseFiles = true
    panel.canChooseDirectories = false
    panel.allowsMultipleSelection = false
    panel.allowedContentTypes = [.json]
    panel.message = message
    panel.prompt = "Import"
    return panel.runModal() == .OK ? panel.url : nil
}

@MainActor
func pickFrameLogFile(message: String) -> URL? {
    let panel = NSOpenPanel()
    panel.canChooseFiles = true
    panel.canChooseDirectories = false
    panel.allowsMultipleSelection = false
    panel.allowedContentTypes = [.commaSeparatedText, .plainText, .log, .data]
    panel.message = message
    panel.prompt = "Import"
    return panel.runModal() == .OK ? panel.url : nil
}

// MARK: - AppModel: AutoLab + Performance Autopilot actions

extension AppModel {
    // MARK: AutoLab

    func refreshExperiments() async {
        do {
            let res = try await core.call(method: "autolab.list_experiments")
            experiments = res["experiments"]?.arrayValue ?? []
            if selectedExperimentID == nil || !experiments.contains(where: { $0["id"]?.stringValue == selectedExperimentID }) {
                selectedExperimentID = experiments.first?["id"]?.stringValue
            }
            ensureAutopilotDefaults()
        } catch {
            self.error = error.localizedDescription
        }
    }

    func createExperiment(name: String, notes: String, experimentType: String, gameID: String, hardwareSnapshotID: String) async {
        error = nil
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { error = "Experiment name is required"; return }
        let params: [String: Any] = [
            "name": trimmed,
            "notes": notes,
            "experiment_type": experimentType,
            "game_id": gameID,
            "hardware_snapshot_id": hardwareSnapshotID
        ]
        do {
            let res = try await core.call(method: "autolab.create_experiment", params: params)
            status = "Experiment created (Draft)"
            await refreshExperiments()
            if let id = res["id"]?.stringValue { selectedExperimentID = id }
        } catch {
            self.error = error.localizedDescription
            status = "Create experiment failed"
        }
    }

    func addConfiguration(experimentID: String, name: String, backend: String, qualityPreset: String) async {
        error = nil
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { error = "Configuration name is required"; return }
        var params: [String: Any] = ["experiment_id": experimentID, "name": trimmed]
        if !backend.isEmpty { params["graphics_backend"] = backend }
        if !qualityPreset.isEmpty { params["quality_preset"] = qualityPreset }
        do {
            _ = try await core.call(method: "autolab.add_configuration", params: params)
            status = "Configuration added"
            await refreshExperiments()
        } catch {
            self.error = error.localizedDescription
            status = "Add configuration failed"
        }
    }

    func startExperiment(_ id: String) async {
        error = nil
        do {
            _ = try await core.call(method: "autolab.start_experiment", params: ["experiment_id": id])
            status = "Experiment started — import measured benchmark results next"
            await refreshExperiments()
        } catch {
            self.error = error.localizedDescription
            status = "Start experiment failed"
        }
    }

    func completeExperiment(_ id: String) async {
        error = nil
        do {
            _ = try await core.call(method: "autolab.complete_experiment", params: ["experiment_id": id])
            status = "Experiment completed"
            await refreshExperiments()
        } catch {
            self.error = error.localizedDescription
            status = "Complete experiment failed"
        }
    }

    /// Imports a benchmark result JSON file (measured data) into an experiment.
    @discardableResult
    func importBenchmarkResult(experimentID: String, from url: URL) async -> Bool {
        error = nil
        do {
            let data = try Data(contentsOf: url)
            guard let obj = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
                error = "Benchmark file must be a JSON object with measured data"
                status = "Import failed"
                return false
            }
            var params = obj
            params["experiment_id"] = experimentID
            let res = try await core.call(method: "autolab.add_result", params: params)
            if let fps = res["fps_average"]?.doubleValue {
                status = String(format: "Benchmark result imported (avg %.1f FPS)", fps)
            } else {
                status = "Benchmark result imported"
            }
            await refreshExperiments()
            return true
        } catch {
            self.error = error.localizedDescription
            status = "Import benchmark result failed"
            return false
        }
    }

    /// Imports a real frame-time log (PresentMon CSV or NOVA frame_time_ms CSV),
    /// computes stats via nova-benchmark, and attaches the measured result.
    @discardableResult
    func importFrameTimeLog(experimentID: String, from url: URL) async -> Bool {
        error = nil
        do {
            let data = try Data(contentsOf: url)
            guard let content = String(data: data, encoding: .utf8) ?? String(data: data, encoding: .ascii) else {
                error = "Frame log must be a UTF-8 text/CSV file"
                status = "Import failed"
                return false
            }
            let analysis = try await core.call(method: "benchmark.analyze_frame_log", params: [
                "content": content,
                "source_name": url.lastPathComponent,
                "format": "auto"
            ])
            guard let suggested = analysis["suggested_result"]?.objectValue else {
                error = "Frame log analysis did not return a suggested result"
                status = "Import failed"
                return false
            }
            // Pass the measured suggestion as a benchmark result (no synthetic data).
            var params = suggested
            params["experiment_id"] = .string(experimentID)
            if params["source"] == nil { params["source"] = .string("frame_log") }
            let res = try await core.call(method: "autolab.add_result", json: params)
            let fps = res["fps_average"]?.doubleValue ?? analysis["analysis"]?["fps_average"]?.doubleValue
            if let fps {
                status = String(format: "Frame-time log imported (%@, avg %.1f FPS)", analysis["analysis"]?["format"]?.stringValue ?? "csv", fps)
            } else {
                status = "Frame-time log imported"
            }
            await refreshExperiments()
            return true
        } catch {
            self.error = error.localizedDescription
            status = "Frame-time log import failed"
            return false
        }
    }

    func compareResults(experimentID: String, configA: String, configB: String, resultA: JSONValue, resultB: JSONValue) async {
        error = nil
        do {
            let ra = try jsonObject(from: resultA)
            let rb = try jsonObject(from: resultB)
            let res = try await core.call(method: "autolab.compare_ab", params: [
                "experiment_id": experimentID,
                "config_a_id": configA,
                "config_b_id": configB,
                "result_a": ra,
                "result_b": rb
            ])
            lastComparison = res
            status = "A/B comparison computed"
        } catch {
            self.error = error.localizedDescription
            status = "Comparison failed"
        }
    }

    // MARK: Performance Autopilot

    var allBenchmarkResults: [BenchmarkPick] {
        var picks: [BenchmarkPick] = []
        for exp in experiments {
            let expName = exp["name"]?.stringValue ?? "Experiment"
            let expId = exp["id"]?.stringValue ?? ""
            for r in exp["results"]?.arrayValue ?? [] {
                let id = r["id"]?.stringValue ?? UUID().uuidString
                let backend = r["graphics_backend"]?.stringValue ?? "unspecified backend"
                let fps = r["fps_average"]?.doubleValue.map { String(format: "%.1f FPS", $0) } ?? "no FPS"
                picks.append(BenchmarkPick(id: id, label: "\(expName) • \(backend) • \(fps)", result: r, experimentId: expId))
            }
        }
        return picks
    }

    func ensureAutopilotDefaults() {
        if selectedReportForAnalysis == nil || !reports.contains(where: { $0.id == selectedReportForAnalysis }) {
            selectedReportForAnalysis = reports.first?.id
        }
        let picks = allBenchmarkResults
        if selectedBaselineResultID == nil || !picks.contains(where: { $0.id == selectedBaselineResultID }) {
            selectedBaselineResultID = picks.first?.id
        }
    }

    func refreshAutopilot() async {
        do {
            let p = try await core.call(method: "adaptive.pending_proposals")
            let r = try await core.call(method: "adaptive.get_records")
            pendingProposals = p["proposals"]?.arrayValue ?? []
            optimizationRecords = r["records"]?.arrayValue ?? []
            ensureAutopilotDefaults()
        } catch {
            self.error = error.localizedDescription
        }
    }

    func analyzeAndPropose(report: JSONValue, baseline: JSONValue) async {
        error = nil
        do {
            let r = try jsonObject(from: report)
            let b = try jsonObject(from: baseline)
            let res = try await core.call(method: "adaptive.analyze_and_propose", params: ["report": r, "baseline": b])
            await refreshAutopilot()
            let count = res["proposals"]?.arrayValue?.count ?? 0
            status = "Autopilot generated \(count) proposal(s)"
        } catch {
            self.error = error.localizedDescription
            status = "Autopilot analysis failed"
        }
    }

    func applyProposal(_ proposal: JSONValue, baselineResultID: String?) async {
        error = nil
        do {
            var params: [String: Any] = ["proposal": try jsonObject(from: proposal)]
            if let baselineResultID { params["baseline_result_id"] = baselineResultID }
            _ = try await core.call(method: "adaptive.apply_proposal", params: params)
            status = "Proposal applied (recorded; system unchanged)"
            await refreshAutopilot()
        } catch {
            self.error = error.localizedDescription
            status = "Apply proposal failed"
        }
    }

    func validateOptimization(recordID: String, from url: URL) async {
        error = nil
        do {
            let data = try Data(contentsOf: url)
            guard let obj = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
                error = "Post-change result must be a JSON object with measured data"
                status = "Validation failed"
                return
            }
            let res = try await core.call(method: "adaptive.validate_optimization", params: ["record_id": recordID, "result": obj])
            if let delta = res["improvement_delta_percent"]?.doubleValue {
                status = String(format: "Optimization validated (measured delta %+.1f%%)", delta)
            } else {
                status = "Optimization validated (no stored baseline; delta not computed)"
            }
            await refreshAutopilot()
        } catch {
            self.error = error.localizedDescription
            status = "Validation failed"
        }
    }

    func revertOptimization(recordID: String) async {
        error = nil
        do {
            _ = try await core.call(method: "adaptive.revert_optimization", params: ["record_id": recordID])
            status = "Optimization reverted"
            await refreshAutopilot()
        } catch {
            self.error = error.localizedDescription
            status = "Revert failed"
        }
    }
}

// MARK: - AutoLab views

struct AutoLabView: View {
    @ObservedObject var model: AppModel
    @State private var showNewExperiment = false

    var body: some View {
        HSplitView {
            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    Text("AutoLab").font(.title2).bold()
                    Spacer()
                    Button("Refresh") { Task { await model.refreshExperiments() } }
                    Button("New Experiment") { showNewExperiment = true }
                        .buttonStyle(.borderedProminent)
                }.padding()
                if model.experiments.isEmpty {
                    ContentUnavailableView(
                        "No experiments yet",
                        systemImage: "flask",
                        description: Text("Create an experiment to compare runtime/backend configurations using measured benchmark data.")
                    )
                } else {
                    List(selection: $model.selectedExperimentID) {
                        ForEach(Array(model.experiments.enumerated()), id: \.offset) { _, exp in
                            let id = exp["id"]?.stringValue ?? ""
                            VStack(alignment: .leading, spacing: 3) {
                                Text(exp["name"]?.stringValue ?? "Untitled").font(.headline)
                                HStack(spacing: 6) {
                                    Text(exp["status"]?.stringValue ?? "?")
                                        .font(.caption)
                                        .padding(.horizontal, 6).padding(.vertical, 2)
                                        .background(.quaternary).clipShape(Capsule())
                                    Text(exp["experiment_type"]?.stringValue ?? "?").font(.caption).foregroundStyle(.secondary)
                                }
                                Text("\(exp["configurations"]?.arrayValue?.count ?? 0) configuration(s) • \(exp["results"]?.arrayValue?.count ?? 0) result(s)")
                                    .font(.caption2).foregroundStyle(.secondary)
                            }
                            .padding(.vertical, 3)
                            .tag(id)
                        }
                    }
                }
            }.frame(minWidth: 320)

            Group {
                if let exp = model.selectedExperiment {
                    ExperimentDetailView(model: model, experiment: exp)
                } else {
                    ContentUnavailableView(
                        "Select an experiment",
                        systemImage: "flask",
                        description: Text("Experiments, configurations, and benchmark results are stored locally in SQLite.")
                    )
                }
            }.frame(minWidth: 520)
        }
        .sheet(isPresented: $showNewExperiment) {
            NewExperimentSheet(model: model, isPresented: $showNewExperiment)
        }
    }
}

struct NewExperimentSheet: View {
    @ObservedObject var model: AppModel
    @Binding var isPresented: Bool
    @State private var name = ""
    @State private var notes = ""
    @State private var experimentType = "ABTest"
    @State private var gameID = ""
    @State private var creating = false

    private let types = ["ABTest", "SingleRun", "StabilityTest"]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("New Experiment").font(.title3).bold()
            Form {
                TextField("Name", text: $name)
                Picker("Type", selection: $experimentType) {
                    ForEach(types, id: \.self) { Text($0) }
                }
                Picker("Game", selection: $gameID) {
                    Text("None").tag("")
                    ForEach(model.games) { g in Text(g.name).tag(g.id) }
                }
                TextField("Notes", text: $notes)
            }
            .formStyle(.grouped)
            Text("Hardware snapshot: \(model.hardware?["id"]?.stringValue ?? "none")")
                .font(.caption).foregroundStyle(.secondary)
            HStack {
                Spacer()
                Button("Cancel") { isPresented = false }
                    .keyboardShortcut(.cancelAction)
                Button("Create") {
                    creating = true
                    Task {
                        await model.createExperiment(
                            name: name,
                            notes: notes,
                            experimentType: experimentType,
                            gameID: gameID,
                            hardwareSnapshotID: model.hardware?["id"]?.stringValue ?? ""
                        )
                        creating = false
                        if model.error == nil { isPresented = false }
                    }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty || creating)
            }
        }
        .padding(20)
        .frame(width: 480)
    }
}

struct ExperimentDetailView: View {
    @ObservedObject var model: AppModel
    let experiment: JSONValue

    @State private var configName = ""
    @State private var configBackend = "dxvk"
    @State private var configQuality = "Balanced"

    @State private var configA = ""
    @State private var configB = ""
    @State private var resultA = ""
    @State private var resultB = ""

    private let backends = ["dxvk", "d3dmetal", "wined3d", "vulkan", "moltenvk", "none"]
    private let qualities = ["Low", "Balanced", "High", "Ultra"]

    private var expID: String { experiment["id"]?.stringValue ?? "" }
    private var status: String { experiment["status"]?.stringValue ?? "Draft" }
    private var configs: [JSONValue] { experiment["configurations"]?.arrayValue ?? [] }
    private var results: [JSONValue] { experiment["results"]?.arrayValue ?? [] }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                header
                stateActions
                configurationsBox
                resultsBox
                if results.count >= 2 && configs.count >= 2 {
                    comparisonBox
                }
                DisclosureGroup("Raw Experiment JSON") {
                    ScrollView(.horizontal) {
                        Text(experiment.prettyPrinted())
                            .font(.system(.caption, design: .monospaced))
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }.padding()
        }
        .task(id: "\(expID)-\(configs.count)-\(results.count)") {
            syncSelections()
        }
    }

    private func syncSelections() {
        let cfgIDs = configs.compactMap { $0["id"]?.stringValue }
        let resIDs = results.compactMap { $0["id"]?.stringValue }
        if !cfgIDs.contains(configA) { configA = cfgIDs.first ?? "" }
        if !cfgIDs.contains(configB) || configB == configA {
            configB = cfgIDs.first(where: { $0 != configA }) ?? cfgIDs.last ?? ""
        }
        if !resIDs.contains(resultA) { resultA = resIDs.first ?? "" }
        if !resIDs.contains(resultB) || resultB == resultA {
            resultB = resIDs.first(where: { $0 != resultA }) ?? resIDs.last ?? ""
        }
    }

    private var header: some View {
        let gameLabel = (experiment["game_id"]?.stringValue).flatMap { $0.isEmpty ? nil : $0 } ?? "—"
        let hwLabel = (experiment["hardware_snapshot_id"]?.stringValue).flatMap { $0.isEmpty ? nil : String($0.prefix(8)) } ?? "—"
        let completed = experiment["completed_at"]?.stringValue
        return VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(experiment["name"]?.stringValue ?? "Experiment").font(.title2).bold()
                Spacer()
                Text(status).font(.caption)
                    .padding(.horizontal, 8).padding(.vertical, 3)
                    .background(.quaternary).clipShape(Capsule())
            }
            Text("Type: \(experiment["experiment_type"]?.stringValue ?? "?")  •  Game: \(gameLabel)  •  Hardware: \(hwLabel)")
                .font(.caption).foregroundStyle(.secondary)
            if let desc = experiment["description"]?.stringValue, !desc.isEmpty {
                Text(desc).font(.caption)
            }
            if let notes = experiment["notes"]?.stringValue, !notes.isEmpty {
                Text("Notes: \(notes)").font(.caption).foregroundStyle(.secondary)
            }
            Text("Created \(experiment["created_at"]?.stringValue ?? "?")\(completed.map { " • completed \($0)" } ?? "")")
                .font(.caption2).foregroundStyle(.secondary)
        }
    }

    @ViewBuilder
    private var stateActions: some View {
        HStack(spacing: 10) {
            switch status {
            case "Draft":
                Button("Start Experiment") { Task { await model.startExperiment(expID) } }
                    .buttonStyle(.borderedProminent)
                    .disabled(configs.isEmpty)
                if configs.isEmpty {
                    Text("Add at least one configuration to start.").font(.caption).foregroundStyle(.secondary)
                }
            case "Running":
                Button("Complete Experiment") { Task { await model.completeExperiment(expID) } }
                    .buttonStyle(.borderedProminent)
                    .disabled(results.isEmpty)
                Text("Import measured benchmark results below (real data only).")
                    .font(.caption).foregroundStyle(.secondary)
            default:
                EmptyView()
            }
            Spacer()
            Button("Refresh") { Task { await model.refreshExperiments() } }
        }
    }

    private var configurationsBox: some View {
        GroupBox("Configurations (\(configs.count))") {
            VStack(alignment: .leading, spacing: 8) {
                if configs.isEmpty {
                    Text("No configurations yet.").font(.caption).foregroundStyle(.secondary)
                }
                ForEach(Array(configs.enumerated()), id: \.offset) { i, c in
                    VStack(alignment: .leading, spacing: 2) {
                        Text("\(i + 1). \(c["name"]?.stringValue ?? "Config")").font(.subheadline).bold()
                        Text(configSummary(c)).font(.caption).foregroundStyle(.secondary)
                    }
                    .padding(6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.quaternary.opacity(0.3))
                    .clipShape(RoundedRectangle(cornerRadius: 6))
                }
                if status == "Draft" {
                    Divider()
                    HStack {
                        TextField("New configuration name", text: $configName)
                        Picker("Backend", selection: $configBackend) {
                            ForEach(backends, id: \.self) { Text($0) }
                        }.frame(width: 150)
                        Picker("Quality", selection: $configQuality) {
                            ForEach(qualities, id: \.self) { Text($0) }
                        }.frame(width: 130)
                        Button("Add") {
                            let name = configName.trimmingCharacters(in: .whitespacesAndNewlines)
                            guard !name.isEmpty else {
                                model.error = "Configuration name is required"
                                return
                            }
                            let backend = configBackend == "none" ? "" : configBackend
                            configName = ""
                            Task { await model.addConfiguration(experimentID: expID, name: name, backend: backend, qualityPreset: configQuality) }
                        }
                        .disabled(configName.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                }
            }
            .padding(.top, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func configSummary(_ c: JSONValue) -> String {
        var parts: [String] = []
        parts.append("Backend: \(c["graphics_backend"]?.stringValue ?? "unspecified")")
        if let q = c["quality_preset"]?.stringValue, !q.isEmpty { parts.append("Quality: \(q)") }
        if let w = c["resolution_width"]?.doubleValue, let h = c["resolution_height"]?.doubleValue {
            parts.append("Resolution: \(Int(w))x\(Int(h))")
        }
        if let notes = c["notes"]?.stringValue, !notes.isEmpty { parts.append("Notes: \(notes)") }
        return parts.joined(separator: "  •  ")
    }

    private var resultsBox: some View {
        GroupBox("Benchmark Results (\(results.count))") {
            VStack(alignment: .leading, spacing: 8) {
                if results.isEmpty {
                    Text(status == "Running"
                         ? "No results yet. Import measured data (JSON) from a real benchmark run — NOVA never generates synthetic benchmarks."
                         : "No benchmark results recorded.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                ForEach(Array(results.enumerated()), id: \.offset) { i, r in
                    VStack(alignment: .leading, spacing: 3) {
                        HStack {
                            Text("#\(i + 1) \(r["graphics_backend"]?.stringValue ?? "unspecified backend")").font(.subheadline).bold()
                            Spacer()
                            Text(r["completed"]?.boolValue == true ? "completed" : "incomplete")
                                .font(.caption2)
                                .padding(.horizontal, 6).padding(.vertical, 2)
                                .background(.quaternary).clipShape(Capsule())
                        }
                        Text("Avg FPS: \(num(r["fps_average"]?.doubleValue))  •  1% lows: \(num(r["fps_1pct_lows"]?.doubleValue))  •  Frame avg: \(num(r["frame_time_avg_ms"]?.doubleValue)) ms  •  P99: \(num(r["frame_time_p99_ms"]?.doubleValue)) ms")
                            .font(.caption)
                        Text("Max memory: \(bytes(r["max_memory_bytes"]?.doubleValue))  •  Avg CPU: \(num(r["avg_cpu_percent"]?.doubleValue))%  •  Stutters: \(Int(r["stutters_detected"]?.doubleValue ?? 0))  •  Source: \(r["source"]?.stringValue ?? "?") (\(r["confidence"]?.stringValue ?? "?"))")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                    .padding(6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.quaternary.opacity(0.3))
                    .clipShape(RoundedRectangle(cornerRadius: 6))
                }
                if status == "Running" {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Button("Import Benchmark Result JSON...") {
                                if let url = pickJSONFile(message: "Select a JSON file with measured benchmark data (snapshots / FPS / frame times).") {
                                    Task { _ = await model.importBenchmarkResult(experimentID: expID, from: url) }
                                }
                            }
                            Button("Import Frame-Time Log (CSV)...") {
                                if let url = pickFrameLogFile(message: "Select a real frame-time log (PresentMon CSV with TimeInSeconds/msBetweenPresents, or CSV with frame_time_ms). NOVA computes stats locally; it does not capture frames.") {
                                    Task { _ = await model.importFrameTimeLog(experimentID: expID, from: url) }
                                }
                            }
                        }
                        Text("Real measured data only: JSON benchmark snapshots/metrics, or a PresentMon/NOVA frame-time CSV. NOVA computes FPS/1%/0.1% lows/stutter from the log; no synthetic data, no in-app capture.")
                            .font(.caption2).foregroundStyle(.secondary)
                    }
                }
            }
            .padding(.top, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var comparisonBox: some View {
        GroupBox("A/B Comparison") {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Picker("Config A", selection: $configA) {
                        ForEach(Array(configs.enumerated()), id: \.offset) { i, c in
                            Text(c["name"]?.stringValue ?? "Config \(i + 1)").tag(c["id"]?.stringValue ?? "")
                        }
                    }
                    Picker("Result A", selection: $resultA) {
                        ForEach(Array(results.enumerated()), id: \.offset) { i, r in
                            Text(resultLabel(r, index: i)).tag(r["id"]?.stringValue ?? "")
                        }
                    }
                }
                HStack {
                    Picker("Config B", selection: $configB) {
                        ForEach(Array(configs.enumerated()), id: \.offset) { i, c in
                            Text(c["name"]?.stringValue ?? "Config \(i + 1)").tag(c["id"]?.stringValue ?? "")
                        }
                    }
                    Picker("Result B", selection: $resultB) {
                        ForEach(Array(results.enumerated()), id: \.offset) { i, r in
                            Text(resultLabel(r, index: i)).tag(r["id"]?.stringValue ?? "")
                        }
                    }
                }
                Button("Compare A/B") {
                    guard let ra = results.first(where: { $0["id"]?.stringValue == resultA }),
                          let rb = results.first(where: { $0["id"]?.stringValue == resultB }) else {
                        model.error = "Select two benchmark results to compare"
                        return
                    }
                    guard configA != configB, !configA.isEmpty, !configB.isEmpty else {
                        model.error = "Select two different configurations"
                        return
                    }
                    guard resultA != resultB else {
                        model.error = "Select two different results"
                        return
                    }
                    Task { await model.compareResults(experimentID: expID, configA: configA, configB: configB, resultA: ra, resultB: rb) }
                }
                .buttonStyle(.borderedProminent)
                .disabled(configA == configB || resultA == resultB)

                if let comp = model.lastComparison, comp["experiment_id"]?.stringValue == expID {
                    Divider()
                    Text("Winner: \(winnerLabel(comp["winner"]?.stringValue))").font(.headline)
                    Text("FPS delta: \(pct(comp["fps_delta_percent"]?.doubleValue))  •  Frame time delta: \(pct(comp["frame_time_delta_percent"]?.doubleValue))  •  Memory delta: \(pct(comp["memory_delta_percent"]?.doubleValue))")
                        .font(.caption)
                    Text("Confidence: \(comp["confidence"]?.stringValue ?? "?"). Positive deltas mean B is higher than A. Computed from recorded measurements only.")
                        .font(.caption2).foregroundStyle(.secondary)
                }
            }
            .padding(.top, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func resultLabel(_ r: JSONValue, index: Int) -> String {
        let backend = r["graphics_backend"]?.stringValue ?? "backend?"
        let fps = r["fps_average"]?.doubleValue.map { String(format: "%.1f FPS", $0) } ?? "no FPS"
        return "#\(index + 1) \(backend) • \(fps)"
    }
}

// MARK: - Performance Autopilot view

struct AutopilotView: View {
    @ObservedObject var model: AppModel

    private var baselinePicks: [BenchmarkPick] { model.allBenchmarkResults }
    private var selectedReport: JSONValue? {
        model.reports.first { $0.id == model.selectedReportForAnalysis }?.raw
    }
    private var selectedBaseline: BenchmarkPick? {
        baselinePicks.first { $0.id == model.selectedBaselineResultID }
    }

    var body: some View {
        HSplitView {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    HStack {
                        Text("Performance Autopilot").font(.title2).bold()
                        Spacer()
                        Button("Refresh") { Task { await model.refreshAutopilot() } }
                    }
                    Text("Deterministic, rule-based proposals. Applying records a reversible optimization record; NOVA does not modify system settings or game files in this phase. Validation computes a real FPS delta only when a stored baseline is available.")
                        .font(.caption).foregroundStyle(.secondary)
                    analysisBox
                    proposalsBox
                }.padding()
            }.frame(minWidth: 480)

            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Text("Optimization Records (\(model.optimizationRecords.count))").font(.title3).bold()
                    if model.optimizationRecords.isEmpty {
                        ContentUnavailableView(
                            "No optimization records",
                            systemImage: "gauge.with.dots.needle.67percent",
                            description: Text("Apply a proposal to create a reversible record, then validate it with a real post-change benchmark or revert it.")
                        )
                    } else {
                        ForEach(Array(model.optimizationRecords.enumerated()), id: \.offset) { _, rec in
                            recordCard(rec)
                        }
                    }
                }.padding()
            }.frame(minWidth: 420)
        }
    }

    private var analysisBox: some View {
        GroupBox("Analyze (saved report + stored baseline result)") {
            VStack(alignment: .leading, spacing: 8) {
                if model.reports.isEmpty {
                    Text("No diagnostic reports yet. Generate one from Game Library so the Autopilot can read warnings/blockers.")
                        .font(.caption).foregroundStyle(.secondary)
                } else {
                    Picker("Report", selection: $model.selectedReportForAnalysis) {
                        ForEach(model.reports) { r in
                            Text("\(r.gameName) — \(r.status) (\(r.createdAt.prefix(19)))").tag(Optional(r.id))
                        }
                    }
                }
                if baselinePicks.isEmpty {
                    Text("No stored benchmark results yet. Create an experiment, add measured results, then return here.")
                        .font(.caption).foregroundStyle(.secondary)
                } else {
                    Picker("Baseline result", selection: $model.selectedBaselineResultID) {
                        ForEach(baselinePicks) { b in
                            Text(b.label).tag(Optional(b.id))
                        }
                    }
                }
                Button("Analyze & Propose") {
                    guard let report = selectedReport else {
                        model.error = "Select a saved report"
                        return
                    }
                    guard let baseline = selectedBaseline?.result, baseline.objectValue != nil else {
                        model.error = "Select a stored baseline benchmark result"
                        return
                    }
                    Task { await model.analyzeAndPropose(report: report, baseline: baseline) }
                }
                .buttonStyle(.borderedProminent)
                .disabled(selectedReport == nil || selectedBaseline == nil)
            }
            .padding(.top, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var proposalsBox: some View {
        GroupBox("Pending Proposals (\(model.pendingProposals.count))") {
            VStack(alignment: .leading, spacing: 8) {
                if model.pendingProposals.isEmpty {
                    Text("No pending proposals. Run Analyze & Propose to generate rule-based suggestions from a saved report and a stored benchmark result.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                ForEach(Array(model.pendingProposals.enumerated()), id: \.offset) { _, p in
                    proposalCard(p)
                }
            }
            .padding(.top, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func proposalCard(_ p: JSONValue) -> some View {
        let applicable = p["applicable"]?.boolValue == true
        let title = p["title"]?.stringValue ?? "Proposal"
        let baselineLabel = selectedBaseline?.label
        let changes = p["changes"]?.arrayValue ?? []
        let notes = p["applicability_notes"]?.arrayValue ?? []
        return VStack(alignment: .leading, spacing: 5) {
            HStack {
                Text(title).font(.subheadline).bold()
                Spacer()
                Text("\(p["confidence"]?.stringValue ?? "?") confidence / \(p["risk_level"]?.stringValue ?? "?") risk")
                    .font(.caption2)
                    .padding(.horizontal, 6).padding(.vertical, 2)
                    .background(.quaternary).clipShape(Capsule())
            }
            Text("\(p["category"]?.stringValue ?? "?") • profile \(p["profile"]?.stringValue ?? "?")")
                .font(.caption).foregroundStyle(.secondary)
            Text(p["rationale"]?.stringValue ?? "").font(.caption)
            Text("Expected impact: \(p["expected_impact"]?.stringValue ?? "")").font(.caption).foregroundStyle(.secondary)
            ForEach(Array(changes.enumerated()), id: \.offset) { _, c in
                let current = c["current_value"]?.stringValue ?? "(unset)"
                let reversible = c["reversible"]?.boolValue == true ? "[reversible]" : "[NOT reversible]"
                Text("• \(c["key"]?.stringValue ?? "?"): \(current) → \(c["proposed_value"]?.stringValue ?? "?") \(reversible)")
                    .font(.system(.caption, design: .monospaced))
            }
            ForEach(Array(notes.enumerated()), id: \.offset) { _, n in
                Text("Note: \(n.stringValue ?? "")").font(.caption2).foregroundStyle(.secondary)
            }
            HStack {
                Button(applicable ? "Apply (record only)" : "Not applicable") {
                    Task { await model.applyProposal(p, baselineResultID: selectedBaseline?.id) }
                }
                .buttonStyle(.bordered)
                .disabled(!applicable)
                Text(baselineLabel.map { "Validation baseline: \($0)" } ?? "No stored baseline selected — delta cannot be computed")
                    .font(.caption2).foregroundStyle(.secondary)
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.3))
        .clipShape(RoundedRectangle(cornerRadius: 8))
    }

    private func recordCard(_ rec: JSONValue) -> some View {
        let id = rec["id"]?.stringValue ?? ""
        let status = rec["status"]?.stringValue ?? "?"
        let delta = rec["improvement_delta_percent"]?.doubleValue
        let canAct = status == "Applied" || status == "Validated"
        let revertedAt = rec["reverted_at"]?.stringValue
        return VStack(alignment: .leading, spacing: 5) {
            HStack {
                Text(status).font(.subheadline).bold()
                    .padding(.horizontal, 6).padding(.vertical, 2)
                    .background(.quaternary).clipShape(Capsule())
                Spacer()
                Text("proposal \(String((rec["proposal_id"]?.stringValue ?? "").prefix(8)))")
                    .font(.caption2).foregroundStyle(.secondary)
            }
            Text("Applied: \(rec["applied_at"]?.stringValue ?? "?")\(revertedAt.map { " • reverted \($0)" } ?? "")")
                .font(.caption2).foregroundStyle(.secondary)
            Text(delta.map { String(format: "Measured FPS delta: %+.1f%%", $0) } ?? "FPS delta: not computed (needs a stored baseline and a completed post-change result)")
                .font(.caption)
            if let notes = rec["notes"]?.stringValue, !notes.isEmpty {
                Text(notes).font(.caption2).foregroundStyle(.secondary)
            }
            if canAct {
                HStack {
                    Button("Validate with result JSON...") {
                        if let url = pickJSONFile(message: "Select the JSON file with the post-change measured benchmark result.") {
                            Task { await model.validateOptimization(recordID: id, from: url) }
                        }
                    }.buttonStyle(.bordered)
                    Button("Revert") {
                        Task { await model.revertOptimization(recordID: id) }
                    }.buttonStyle(.bordered)
                }
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.3))
        .clipShape(RoundedRectangle(cornerRadius: 8))
    }
}

// MARK: - Formatting helpers

private func num(_ value: Double?) -> String {
    guard let value else { return "—" }
    return String(format: "%.1f", value)
}

private func pct(_ value: Double?) -> String {
    guard let value else { return "n/a" }
    return String(format: "%+.1f%%", value)
}

private func winnerLabel(_ winner: String?) -> String {
    switch winner {
    case "A": return "A"
    case "B": return "B"
    case "tie": return "Tie"
    default: return "n/a"
    }
}
