import SwiftUI
import AppKit

// MARK: - AppModel: Intelligence Layer actions (Phase 6)

extension AppModel {
    func ensureIntelligenceDefaults() {
        let reportIDs = reports.map { $0.id }
        if selectedReportForExplanation == nil || !reportIDs.contains(selectedReportForExplanation ?? "") {
            selectedReportForExplanation = reportIDs.first
        }
        if selectedReportForFailure == nil || !reportIDs.contains(selectedReportForFailure ?? "") {
            selectedReportForFailure = reportIDs.first
        }
        let failureIDs = failureClassifications.compactMap { $0["id"]?.stringValue }
        if let id = selectedFailureForExplanation, !failureIDs.contains(id) {
            selectedFailureForExplanation = nil
        }
        let shaderIDs = shaderDiagnoses.compactMap { $0["id"]?.stringValue }
        if let id = selectedShaderForExplanation, !shaderIDs.contains(id) {
            selectedShaderForExplanation = nil
        }
        let benchIDs = allBenchmarkResults.map { $0.id }
        if let id = selectedBenchmarkForExplanation, !benchIDs.contains(id) {
            selectedBenchmarkForExplanation = nil
        }
        let providerIDs = providers.compactMap { $0["id"]?.stringValue }
        if !providerIDs.isEmpty && !providerIDs.contains(selectedProviderID) {
            selectedProviderID = providerIDs.first ?? "local-evidence"
        }
    }

    func refreshIntelligence() async {
        do {
            let rules = try await core.call(method: "intelligence.failure_rules")
            let catalog = try await core.call(method: "intelligence.shader_catalog")
            let prov = try await core.call(method: "intelligence.providers")
            let failures = try await core.call(method: "intelligence.list_failures")
            let shaders = try await core.call(method: "intelligence.list_shader_diagnoses")
            let exps = try await core.call(method: "intelligence.list_explanations")
            let llm = try? await core.call(method: "intelligence.llm_status")
            failureRules = rules["rules"]?.arrayValue ?? []
            shaderCatalog = catalog["issues"]?.arrayValue ?? []
            providers = prov["providers"]?.arrayValue ?? []
            failureClassifications = failures["classifications"]?.arrayValue ?? []
            shaderDiagnoses = shaders["diagnoses"]?.arrayValue ?? []
            explanations = exps["explanations"]?.arrayValue ?? []
            if let llm {
                llmStatus = llm
                llmModels = llm["models"]?.arrayValue ?? []
                let effective = llm["effective_model"]?.stringValue ?? ""
                let stored = llm["stored_model"]?.stringValue ?? ""
                let recommended = llm["recommended_model"]?.stringValue ?? ""
                if selectedLlmModel.isEmpty || selectedLlmModel == effective || selectedLlmModel == stored {
                    selectedLlmModel = stored.isEmpty ? (effective.isEmpty ? recommended : effective) : stored
                }
            }
            ensureIntelligenceDefaults()
        } catch {
            self.error = error.localizedDescription
        }
    }

    func refreshLlmStatus() async {
        do {
            let llm = try await core.call(method: "intelligence.llm_status")
            llmStatus = llm
            llmModels = llm["models"]?.arrayValue ?? []
            let stored = llm["stored_model"]?.stringValue ?? ""
            let effective = llm["effective_model"]?.stringValue ?? ""
            let recommended = llm["recommended_model"]?.stringValue ?? ""
            selectedLlmModel = stored.isEmpty ? (effective.isEmpty ? recommended : effective) : stored
            let prov = try await core.call(method: "intelligence.providers")
            providers = prov["providers"]?.arrayValue ?? []
            ensureIntelligenceDefaults()
        } catch {
            self.error = error.localizedDescription
        }
    }

    func setLlmModel(_ name: String?) async {
        error = nil
        do {
            var params: [String: Any] = [:]
            if let name, !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                params["model"] = name
            } else {
                params["model"] = NSNull()
            }
            _ = try await core.call(method: "intelligence.set_llm_model", params: params)
            status = name == nil ? "Local LLM model cleared" : "Local LLM model selected: \(name ?? "")"
            await refreshLlmStatus()
        } catch {
            self.error = error.localizedDescription
            status = "Failed to update local LLM model"
        }
    }

    func classifyFailure(symptoms: String, exitCodeText: String, reportID: String?) async {
        error = nil
        let lines = symptoms
            .split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
            .map { String($0) }
        let exitTrim = exitCodeText.trimmingCharacters(in: .whitespacesAndNewlines)
        var exitCode: Int? = nil
        if !exitTrim.isEmpty {
            guard let parsed = Int(exitTrim) else {
                error = "Exit code must be an integer"
                status = "Failure classification failed"
                return
            }
            exitCode = parsed
        }
        guard !lines.isEmpty || exitCode != nil || reportID != nil else {
            error = "Provide symptoms, an exit code, or select a saved report"
            return
        }
        var params: [String: Any] = ["symptoms": lines]
        if let exitCode { params["exit_code"] = exitCode }
        if let reportID, !reportID.isEmpty { params["report_id"] = reportID }
        do {
            let res = try await core.call(method: "intelligence.classify_failure", params: params)
            lastFailureAnalysis = res
            let primary = res["primary_category"]?.stringValue ?? "Unknown"
            let conf = res["confidence"]?.stringValue ?? "low"
            status = "Failure classified: \(primary) (\(conf))"
            await refreshIntelligence()
        } catch {
            self.error = error.localizedDescription
            status = "Failure classification failed"
        }
    }

    func diagnoseShader(engine: String, api: String, backend: String, symptoms: String) async {
        error = nil
        let lines = symptoms
            .split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
            .map { String($0) }
        var params: [String: Any] = [:]
        if !engine.isEmpty { params["engine"] = engine }
        if !api.isEmpty { params["graphics_api"] = api }
        if !backend.isEmpty { params["backend"] = backend }
        if !lines.isEmpty { params["symptoms"] = lines }
        guard !params.isEmpty else {
            error = "Provide shader symptoms and/or engine/API/backend context"
            return
        }
        do {
            let res = try await core.call(method: "intelligence.diagnose_shader", params: params)
            lastShaderDiagnosis = res
            let count = res["matches"]?.arrayValue?.count ?? 0
            status = "Shader diagnosis: \(count) match(es)"
            await refreshIntelligence()
        } catch {
            self.error = error.localizedDescription
            status = "Shader diagnosis failed"
        }
    }

    func generateExplanation(
        reportID: String?,
        failureID: String?,
        shaderID: String?,
        benchmarkID: String?,
        providerID: String
    ) async {
        error = nil
        var params: [String: Any] = ["provider_id": providerID]
        if let reportID, !reportID.isEmpty { params["report_id"] = reportID }
        if let failureID, !failureID.isEmpty { params["failure_id"] = failureID }
        if let shaderID, !shaderID.isEmpty { params["shader_diagnosis_id"] = shaderID }
        if let benchmarkID, !benchmarkID.isEmpty { params["benchmark_result_id"] = benchmarkID }
        guard params.count > 1 else {
            error = "Select at least one evidence source (report, failure classification, shader diagnosis, or benchmark result)"
            return
        }
        params["constraints"] = ["Static analysis only; no game execution was performed."]
        do {
            let res = try await core.call(method: "intelligence.explain", params: params)
            lastExplanation = res
            status = "Evidence-bound explanation generated (local provider)"
            await refreshIntelligence()
        } catch {
            self.error = error.localizedDescription
            status = "Explanation failed"
        }
    }
}

// MARK: - Intelligence root view

enum IntelligenceTab: String, CaseIterable, Identifiable {
    case explain = "Explain"
    case failure = "Failure Classification"
    case shader = "Shader Intelligence"
    var id: String { rawValue }
}

struct IntelligenceView: View {
    @ObservedObject var model: AppModel
    @State private var tab: IntelligenceTab = .explain

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Intelligence").font(.title2).bold()
                Spacer()
                Button("Refresh") { Task { await model.refreshIntelligence() } }
            }
            .padding(.horizontal).padding(.top).padding(.bottom, 6)

            Text("Rule-based failure classification + shader issue catalog + local evidence-bound explanations. The default provider is deterministic and offline (no LLM, no network). Optional local LLM: NOVA can use an Ollama model you already have on this Mac (loopback only, no cloud, no model downloads). Select a model below; NOVA_LLM_MODEL env var overrides the saved selection.")
                .font(.caption).foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal).padding(.bottom, 8)

            Picker("Mode", selection: $tab) {
                ForEach(IntelligenceTab.allCases) { t in
                    Text(t.rawValue).tag(t)
                }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .padding(.horizontal).padding(.bottom, 8)

            Divider()

            ScrollView {
                Group {
                    switch tab {
                    case .explain: ExplainTab(model: model)
                    case .failure: FailureTab(model: model)
                    case .shader: ShaderTab(model: model)
                    }
                }
                .padding()
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}

// MARK: - Explain tab

struct ExplainTab: View {
    @ObservedObject var model: AppModel

    private var canGenerate: Bool {
        model.selectedReportForExplanation != nil
            || model.selectedFailureForExplanation != nil
            || model.selectedShaderForExplanation != nil
            || model.selectedBenchmarkForExplanation != nil
    }

    private var selectedProviderAvailable: Bool {
        guard let p = model.providers.first(where: { $0["id"]?.stringValue == model.selectedProviderID }),
              let available = p["available"]?.boolValue else { return false }
        return available
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            GroupBox("Evidence Sources (choose at least one)") {
                VStack(alignment: .leading, spacing: 8) {
                    Picker("Compatibility report", selection: $model.selectedReportForExplanation) {
                        Text("None").tag(Optional<String>.none)
                        ForEach(model.reports) { r in
                            Text("\(r.gameName) — \(r.status)").tag(Optional(r.id))
                        }
                    }
                    Picker("Failure classification", selection: $model.selectedFailureForExplanation) {
                        Text("None").tag(Optional<String>.none)
                        ForEach(Array(model.failureClassifications.enumerated()), id: \.offset) { _, f in
                            Text(failureOptionLabel(f)).tag(Optional(f["id"]?.stringValue ?? ""))
                        }
                    }
                    Picker("Shader diagnosis", selection: $model.selectedShaderForExplanation) {
                        Text("None").tag(Optional<String>.none)
                        ForEach(Array(model.shaderDiagnoses.enumerated()), id: \.offset) { _, s in
                            Text(shaderOptionLabel(s)).tag(Optional(s["id"]?.stringValue ?? ""))
                        }
                    }
                    Picker("Benchmark result", selection: $model.selectedBenchmarkForExplanation) {
                        Text("None").tag(Optional<String>.none)
                        ForEach(model.allBenchmarkResults) { b in
                            Text(b.label).tag(Optional(b.id))
                        }
                    }
                    Picker("Provider", selection: $model.selectedProviderID) {
                        ForEach(Array(model.providers.enumerated()), id: \.offset) { _, p in
                            let available = p["available"]?.boolValue == true
                            Text("\(p["name"]?.stringValue ?? "Provider") [\(p["kind"]?.stringValue ?? "?")]\(available ? "" : " (unavailable)")")
                                .tag(p["id"]?.stringValue ?? "")
                        }
                    }
                    if let p = model.providers.first(where: { $0["id"]?.stringValue == model.selectedProviderID }) {
                        let available = p["available"]?.boolValue == true
                        if !available {
                            Text("This provider is unavailable right now. \(p["description"]?.stringValue ?? "")")
                                .font(.caption).foregroundStyle(.orange)
                        } else {
                            Text((p["description"]?.stringValue ?? "") + (p["model"]?.stringValue.map { " Model: \($0)." } ?? ""))
                                .font(.caption).foregroundStyle(.secondary)
                        }
                        if let lims = p["limitations"]?.arrayValue, !lims.isEmpty {
                            ForEach(Array(lims.enumerated()), id: \.offset) { _, l in
                                Text("• \(l.stringValue ?? "")").font(.caption2).foregroundStyle(.secondary)
                            }
                        }
                    }

                    Divider()
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Local LLM (Ollama, optional)").font(.caption).bold()
                        let reachable = model.llmStatus?["server_reachable"]?.boolValue == true
                        let envModel = model.llmStatus?["env_model"]?.stringValue
                        let effective = model.llmStatus?["effective_model"]?.stringValue
                        let source = model.llmStatus?["source"]?.stringValue ?? "none"
                        HStack(spacing: 8) {
                            Circle().fill(reachable ? Color.green : Color.orange).frame(width: 8, height: 8)
                            Text(reachable ? "Local server reachable at \(model.llmStatus?["base_url"]?.stringValue ?? "127.0.0.1:11434")" : "Local server not reachable (start Ollama: `ollama serve`)")
                                .font(.caption2).foregroundStyle(.secondary)
                        }
                        if let envModel, !envModel.isEmpty {
                            Text("Environment override active: NOVA_LLM_MODEL=\(envModel). The saved app selection is not used while this is set.")
                                .font(.caption2).foregroundStyle(.orange)
                        } else {
                            Picker("Installed model", selection: $model.selectedLlmModel) {
                                Text("None (use deterministic provider)").tag("")
                                ForEach(Array(model.llmModels.enumerated()), id: \.offset) { _, m in
                                    let name = m["name"]?.stringValue ?? ""
                                    let detail = [m["parameter_size"]?.stringValue, m["quantization"]?.stringValue].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " ")
                                    Text(detail.isEmpty ? name : "\(name) (\(detail))").tag(name)
                                }
                            }
                            HStack {
                                Button("Use selected model") {
                                    Task { await model.setLlmModel(model.selectedLlmModel.isEmpty ? nil : model.selectedLlmModel) }
                                }
                                .disabled(model.selectedLlmModel == (model.llmStatus?["stored_model"]?.stringValue ?? ""))
                                Button("Disable local LLM") {
                                    Task { await model.setLlmModel(nil) }
                                }
                                .disabled((model.llmStatus?["stored_model"]?.stringValue ?? "").isEmpty)
                                Button("Refresh models") { Task { await model.refreshLlmStatus() } }
                            }
                        }
                        if let recommended = model.llmStatus?["recommended_model"]?.stringValue, !recommended.isEmpty,
                           (model.llmStatus?["stored_model"]?.stringValue ?? "").isEmpty,
                           model.llmStatus?["env_model"]?.stringValue == nil {
                            Text("Recommended (detected): \(recommended). Prefer an *instruct* model; small non-instruct models may hallucinate.")
                                .font(.caption2).foregroundStyle(.secondary)
                        }
                        if let effective, !effective.isEmpty {
                            Text("Effective model: \(effective) (\(source)). LLM output is still evidence-bound and may be wrong; NOVA rejects uncited/unsupported claims.")
                                .font(.caption2).foregroundStyle(.secondary)
                        } else {
                            Text("No local LLM selected. The deterministic local-evidence provider still works.")
                                .font(.caption2).foregroundStyle(.secondary)
                        }
                        if let err = model.llmStatus?["probe_error"]?.stringValue, !err.isEmpty, !reachable {
                            Text("Probe: \(err)")
                                .font(.caption2).foregroundStyle(.secondary)
                                .lineLimit(3)
                        }
                    }
                    HStack {
                        Button("Generate Explanation") {
                            Task {
                                await model.generateExplanation(
                                    reportID: model.selectedReportForExplanation,
                                    failureID: model.selectedFailureForExplanation,
                                    shaderID: model.selectedShaderForExplanation,
                                    benchmarkID: model.selectedBenchmarkForExplanation,
                                    providerID: model.selectedProviderID
                                )
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(!canGenerate || !selectedProviderAvailable)
                        Text("Only the selected, already-stored evidence is used. Missing evidence is never invented.")
                            .font(.caption2).foregroundStyle(.secondary)
                    }
                }
                .padding(.top, 4)
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            if let ex = model.lastExplanation {
                ExplanationCard(explanation: ex)
            } else {
                GroupBox("Explanation") {
                    Text("No explanation generated yet. Pick one or more evidence sources above and press Generate Explanation. Every claim in the result cites the evidence IDs that support it.")
                        .font(.caption).foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }

            if !model.explanations.isEmpty {
                GroupBox("Saved Explanations (\(model.explanations.count))") {
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(Array(model.explanations.prefix(10).enumerated()), id: \.offset) { _, e in
                            let id = e["id"]?.stringValue ?? ""
                            let selected = model.lastExplanation?["id"]?.stringValue == id
                            Button {
                                model.lastExplanation = e
                            } label: {
                                HStack(spacing: 6) {
                                    Text(e["subject"]?.stringValue ?? "Explanation").font(.caption).bold().lineLimit(1)
                                    Spacer()
                                    Text(e["provider_id"]?.stringValue ?? "").font(.caption2).foregroundStyle(.secondary)
                                    Text(String((e["generated_at"]?.stringValue ?? "").prefix(19)))
                                        .font(.caption2).foregroundStyle(.secondary)
                                }
                                .padding(6)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(selected ? Color.accentColor.opacity(0.12) : Color.secondary.opacity(0.06))
                                .clipShape(RoundedRectangle(cornerRadius: 6))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.top, 4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }

    private func failureOptionLabel(_ f: JSONValue) -> String {
        let cat = f["primary_category"]?.stringValue ?? "Unknown"
        let conf = f["confidence"]?.stringValue ?? "low"
        let date = String((f["analyzed_at"]?.stringValue ?? "").prefix(19))
        return "\(cat) (\(conf)) — \(date)"
    }

    private func shaderOptionLabel(_ s: JSONValue) -> String {
        let n = s["matches"]?.arrayValue?.count ?? 0
        let eng = s["engine"]?.stringValue ?? "any engine"
        let api = s["graphics_api"]?.stringValue ?? "any API"
        let date = String((s["diagnosed_at"]?.stringValue ?? "").prefix(19))
        return "\(n) match(es) • \(eng) / \(api) — \(date)"
    }
}

struct ExplanationCard: View {
    let explanation: JSONValue

    var body: some View {
        let claims = explanation["claims"]?.arrayValue ?? []
        let supporting = explanation["supporting_evidence"]?.arrayValue ?? []
        let constraints = explanation["constraints"]?.arrayValue ?? []
        let limitations = explanation["limitations"]?.arrayValue ?? []

        GroupBox("Explanation (evidence-bound)") {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 8) {
                    pill(explanation["provider_name"]?.stringValue ?? "Provider")
                    pill("kind: \(explanation["provider_kind"]?.stringValue ?? "?")")
                    pill(explanation["uses_network"]?.boolValue == true ? "uses network" : "no network")
                    Spacer()
                    Text(String((explanation["generated_at"]?.stringValue ?? "").prefix(19)))
                        .font(.caption2).foregroundStyle(.secondary)
                }
                Text(explanation["subject"]?.stringValue ?? "Explanation").font(.headline)
                Text(explanation["summary"]?.stringValue ?? "").font(.callout)
                if !constraints.isEmpty {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Recorded constraints:").font(.caption2).foregroundStyle(.secondary)
                        ForEach(Array(constraints.enumerated()), id: \.offset) { _, c in
                            Text("• \(c.stringValue ?? "")").font(.caption2).foregroundStyle(.secondary)
                        }
                    }
                }
                Divider()
                Text("Claims (\(claims.count)) — each claim cites its evidence IDs").font(.caption).bold()
                ForEach(Array(claims.enumerated()), id: \.offset) { _, claim in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(claim["text"]?.stringValue ?? "").font(.callout)
                        HStack(spacing: 6) {
                            Text("cites:").font(.caption2).foregroundStyle(.secondary)
                            ForEach(Array((claim["evidence_refs"]?.arrayValue ?? []).enumerated()), id: \.offset) { _, ref in
                                pill(ref.stringValue ?? "")
                            }
                            Text("confidence: \(claim["confidence"]?.stringValue ?? "low")")
                                .font(.caption2).foregroundStyle(.secondary)
                        }
                    }
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.quaternary.opacity(0.3))
                    .clipShape(RoundedRectangle(cornerRadius: 6))
                }
                Divider()
                DisclosureGroup("Supporting evidence (\(supporting.count))") {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(Array(supporting.enumerated()), id: \.offset) { _, e in
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 6) {
                                    Text(e["id"]?.stringValue ?? "")
                                        .font(.system(.caption, design: .monospaced)).bold()
                                    pill(e["kind"]?.stringValue ?? "fact")
                                    Text("source: \(e["source"]?.stringValue ?? "?")")
                                        .font(.caption2).foregroundStyle(.secondary)
                                    if let c = e["confidence"]?.stringValue, !c.isEmpty {
                                        Text("confidence: \(c)").font(.caption2).foregroundStyle(.secondary)
                                    }
                                }
                                Text(e["text"]?.stringValue ?? "").font(.caption)
                            }
                            .padding(6)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(.quaternary.opacity(0.2))
                            .clipShape(RoundedRectangle(cornerRadius: 6))
                        }
                    }
                    .padding(.top, 4)
                }
                if !limitations.isEmpty {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Limitations").font(.caption).bold()
                        ForEach(Array(limitations.enumerated()), id: \.offset) { _, l in
                            Text("• \(l.stringValue ?? "")").font(.caption2).foregroundStyle(.secondary)
                        }
                    }
                }
            }
            .padding(.top, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func pill(_ text: String) -> some View {
        Text(text)
            .font(.caption2)
            .padding(.horizontal, 6).padding(.vertical, 2)
            .background(.quaternary)
            .clipShape(Capsule())
    }
}

// MARK: - Failure Classification tab

struct FailureTab: View {
    @ObservedObject var model: AppModel
    @State private var symptomsText = ""
    @State private var exitCodeText = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            GroupBox("Symptoms & Context") {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Paste observed errors or log lines (one per line). Classification uses only the text you provide; NOVA does not run the game or read logs automatically.")
                        .font(.caption).foregroundStyle(.secondary)
                    TextEditor(text: $symptomsText)
                        .font(.system(.caption, design: .monospaced))
                        .frame(height: 110)
                        .overlay(alignment: .topLeading) {
                            if symptomsText.isEmpty {
                                Text("Example: Failed to compile shader: ps_5_0")
                                    .font(.system(.caption, design: .monospaced))
                                    .foregroundStyle(.secondary)
                                    .padding(.top, 8).padding(.leading, 5)
                                    .allowsHitTesting(false)
                            }
                        }
                    HStack {
                        TextField("Exit code (optional)", text: $exitCodeText).frame(width: 180)
                        Picker("Saved report (optional)", selection: $model.selectedReportForFailure) {
                            Text("None").tag(Optional<String>.none)
                            ForEach(model.reports) { r in
                                Text("\(r.gameName) — \(r.status)").tag(Optional(r.id))
                            }
                        }
                    }
                    HStack {
                        Button("Classify Failure") {
                            Task {
                                await model.classifyFailure(
                                    symptoms: symptomsText,
                                    exitCodeText: exitCodeText,
                                    reportID: model.selectedReportForFailure
                                )
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        Button("Clear") {
                            symptomsText = ""
                            exitCodeText = ""
                        }
                        Text("\(model.failureRules.count) deterministic rules • evidence excerpts shown per match")
                            .font(.caption2).foregroundStyle(.secondary)
                    }
                }
                .padding(.top, 4)
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            if let analysis = model.lastFailureAnalysis {
                FailureAnalysisCard(analysis: analysis)
            }

            if !model.failureClassifications.isEmpty {
                GroupBox("Saved Classifications (\(model.failureClassifications.count))") {
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(Array(model.failureClassifications.prefix(10).enumerated()), id: \.offset) { _, f in
                            let selected = model.lastFailureAnalysis?["id"]?.stringValue == f["id"]?.stringValue
                            Button {
                                model.lastFailureAnalysis = f
                            } label: {
                                HStack(spacing: 6) {
                                    Text(f["primary_category"]?.stringValue ?? "Unknown").font(.caption).bold()
                                    Text("(\(f["confidence"]?.stringValue ?? "low"))").font(.caption2).foregroundStyle(.secondary)
                                    Spacer()
                                    Text(String((f["analyzed_at"]?.stringValue ?? "").prefix(19)))
                                        .font(.caption2).foregroundStyle(.secondary)
                                }
                                .padding(5)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(selected ? Color.accentColor.opacity(0.12) : Color.secondary.opacity(0.06))
                                .clipShape(RoundedRectangle(cornerRadius: 6))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.top, 4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }
}

struct FailureAnalysisCard: View {
    let analysis: JSONValue

    var body: some View {
        let matches = analysis["classifications"]?.arrayValue ?? []
        let notes = analysis["notes"]?.arrayValue ?? []
        GroupBox("Classification Result") {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Text(analysis["primary_category"]?.stringValue ?? "Unknown").font(.title3).bold()
                    Text("confidence: \(analysis["confidence"]?.stringValue ?? "low")")
                        .font(.caption)
                        .padding(.horizontal, 6).padding(.vertical, 2)
                        .background(.quaternary).clipShape(Capsule())
                    Spacer()
                    Text(String((analysis["analyzed_at"]?.stringValue ?? "").prefix(19)))
                        .font(.caption2).foregroundStyle(.secondary)
                }
                if matches.isEmpty {
                    Text("No rule matched the supplied text. That does not mean the game works — see notes.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                ForEach(Array(matches.enumerated()), id: \.offset) { _, m in
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: 6) {
                            Text(m["category"]?.stringValue ?? "Unknown").font(.subheadline).bold()
                            Text("rule: \(m["rule_id"]?.stringValue ?? "?")")
                                .font(.system(.caption2, design: .monospaced))
                                .foregroundStyle(.secondary)
                            Spacer()
                            Text(m["confidence"]?.stringValue ?? "low")
                                .font(.caption2)
                                .padding(.horizontal, 6).padding(.vertical, 2)
                                .background(.quaternary).clipShape(Capsule())
                        }
                        Text(m["reason"]?.stringValue ?? "").font(.caption)
                        ForEach(Array((m["evidence"]?.arrayValue ?? []).enumerated()), id: \.offset) { _, e in
                            Text("\(e["source"]?.stringValue ?? "evidence"): \(e["excerpt"]?.stringValue ?? "")")
                                .font(.system(.caption2, design: .monospaced))
                                .foregroundStyle(.secondary)
                        }
                    }
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.quaternary.opacity(0.3))
                    .clipShape(RoundedRectangle(cornerRadius: 6))
                }
                if !notes.isEmpty {
                    Divider()
                    ForEach(Array(notes.enumerated()), id: \.offset) { _, n in
                        Text("• \(n.stringValue ?? "")").font(.caption2).foregroundStyle(.secondary)
                    }
                }
            }
            .padding(.top, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

// MARK: - Shader Intelligence tab

struct ShaderTab: View {
    @ObservedObject var model: AppModel
    @State private var engine = "Any"
    @State private var api = "Any"
    @State private var backend = "Any"
    @State private var symptomsText = ""

    private let engines = ["Any", "Unity", "Unreal", "Godot", "Generic"]
    private let apis = ["Any", "DirectX 9", "DirectX 11", "DirectX 12", "Vulkan", "OpenGL"]
    private let backends = ["Any", "dxvk", "d3dmetal", "wined3d", "moltenvk", "vkd3d-proton"]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            GroupBox("Shader Symptoms & Context") {
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Picker("Engine", selection: $engine) {
                            ForEach(engines, id: \.self) { Text($0) }
                        }.frame(maxWidth: 220)
                        Picker("Graphics API", selection: $api) {
                            ForEach(apis, id: \.self) { Text($0) }
                        }.frame(maxWidth: 250)
                        Picker("Backend", selection: $backend) {
                            ForEach(backends, id: \.self) { Text($0) }
                        }.frame(maxWidth: 220)
                    }
                    TextEditor(text: $symptomsText)
                        .font(.system(.caption, design: .monospaced))
                        .frame(height: 90)
                        .overlay(alignment: .topLeading) {
                            if symptomsText.isEmpty {
                                Text("Paste shader/pipeline errors, one per line (e.g. failed to compile shader)")
                                    .font(.system(.caption, design: .monospaced))
                                    .foregroundStyle(.secondary)
                                    .padding(.top, 8).padding(.leading, 5)
                                    .allowsHitTesting(false)
                            }
                        }
                    HStack {
                        Button("Diagnose Shader Issues") {
                            Task {
                                await model.diagnoseShader(
                                    engine: engine == "Any" ? "" : engine,
                                    api: api == "Any" ? "" : api,
                                    backend: backend == "Any" ? "" : backend,
                                    symptoms: symptomsText
                                )
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        Text("Matches require symptom text; context alone only lists candidate catalog entries.")
                            .font(.caption2).foregroundStyle(.secondary)
                    }
                }
                .padding(.top, 4)
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            if let diagnosis = model.lastShaderDiagnosis {
                ShaderDiagnosisCard(diagnosis: diagnosis)
            }

            if !model.shaderDiagnoses.isEmpty {
                GroupBox("Saved Diagnoses (\(model.shaderDiagnoses.count))") {
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(Array(model.shaderDiagnoses.prefix(10).enumerated()), id: \.offset) { _, d in
                            let selected = model.lastShaderDiagnosis?["id"]?.stringValue == d["id"]?.stringValue
                            let count = d["matches"]?.arrayValue?.count ?? 0
                            Button {
                                model.lastShaderDiagnosis = d
                            } label: {
                                HStack(spacing: 6) {
                                    Text("\(count) match(es)").font(.caption).bold()
                                    Text("\(d["engine"]?.stringValue ?? "any engine") / \(d["graphics_api"]?.stringValue ?? "any API") / \(d["backend"]?.stringValue ?? "any backend")")
                                        .font(.caption2).foregroundStyle(.secondary)
                                    Spacer()
                                    Text(String((d["diagnosed_at"]?.stringValue ?? "").prefix(19)))
                                        .font(.caption2).foregroundStyle(.secondary)
                                }
                                .padding(5)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(selected ? Color.accentColor.opacity(0.12) : Color.secondary.opacity(0.06))
                                .clipShape(RoundedRectangle(cornerRadius: 6))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.top, 4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }

            DisclosureGroup("Known Shader Issue Catalog (\(model.shaderCatalog.count))") {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(model.shaderCatalog.enumerated()), id: \.offset) { _, issue in
                        ShaderCatalogRow(issue: issue)
                    }
                }
                .padding(.top, 6)
            }
        }
    }
}

struct ShaderDiagnosisCard: View {
    let diagnosis: JSONValue

    var body: some View {
        let matches = diagnosis["matches"]?.arrayValue ?? []
        let candidates = diagnosis["context_candidates"]?.arrayValue ?? []
        let notes = diagnosis["notes"]?.arrayValue ?? []
        GroupBox("Diagnosis Result") {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Text("\(matches.count) symptom-backed match(es)").font(.headline)
                    Spacer()
                    Text(String((diagnosis["diagnosed_at"]?.stringValue ?? "").prefix(19)))
                        .font(.caption2).foregroundStyle(.secondary)
                }
                if !candidates.isEmpty {
                    HStack(spacing: 6) {
                        Text("Context candidates (no symptom match):")
                            .font(.caption2).foregroundStyle(.secondary)
                        ForEach(Array(candidates.enumerated()), id: \.offset) { _, c in
                            Text(c.stringValue ?? "")
                                .font(.system(.caption2, design: .monospaced))
                                .padding(.horizontal, 6).padding(.vertical, 2)
                                .background(.quaternary).clipShape(Capsule())
                        }
                    }
                }
                ForEach(Array(matches.enumerated()), id: \.offset) { _, m in
                    ShaderMatchCard(match: m)
                }
                if !notes.isEmpty {
                    Divider()
                    ForEach(Array(notes.enumerated()), id: \.offset) { _, n in
                        Text("• \(n.stringValue ?? "")").font(.caption2).foregroundStyle(.secondary)
                    }
                }
            }
            .padding(.top, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

struct ShaderMatchCard: View {
    let match: JSONValue

    var body: some View {
        let symptoms = match["matched_symptoms"]?.arrayValue ?? []
        let contextMatched = match["context_matched"]?.arrayValue ?? []
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                Text(match["title"]?.stringValue ?? "Shader issue").font(.subheadline).bold()
                Spacer()
                Text(match["confidence"]?.stringValue ?? "low")
                    .font(.caption2)
                    .padding(.horizontal, 6).padding(.vertical, 2)
                    .background(.quaternary).clipShape(Capsule())
            }
            Text(match["issue_id"]?.stringValue ?? "")
                .font(.system(.caption2, design: .monospaced))
                .foregroundStyle(.secondary)
            Text(match["summary"]?.stringValue ?? "").font(.caption)
            if !contextMatched.isEmpty {
                Text("Context matched: \(contextMatched.compactMap { $0.stringValue }.joined(separator: ", "))")
                    .font(.caption2).foregroundStyle(.secondary)
            }
            if !symptoms.isEmpty {
                Text("Matched symptoms:").font(.caption).bold()
                ForEach(Array(symptoms.enumerated()), id: \.offset) { _, s in
                    Text("• \(s["source"]?.stringValue ?? "symptom"): \(s["excerpt"]?.stringValue ?? "")")
                        .font(.system(.caption2, design: .monospaced))
                        .foregroundStyle(.secondary)
                }
            }
            bulletList("Likely causes", match["likely_causes"]?.arrayValue ?? [])
            bulletList("Diagnostic steps", match["diagnostic_steps"]?.arrayValue ?? [])
            bulletList("Candidate mitigations (unverified, never applied automatically)", match["candidate_mitigations"]?.arrayValue ?? [])
            bulletList("Evidence basis", match["evidence_basis"]?.arrayValue ?? [])
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.3))
        .clipShape(RoundedRectangle(cornerRadius: 6))
    }

    @ViewBuilder
    private func bulletList(_ title: String, _ items: [JSONValue]) -> some View {
        if !items.isEmpty {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.caption).bold()
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    Text("• \(item.stringValue ?? "")").font(.caption2).foregroundStyle(.secondary)
                }
            }
        }
    }
}

struct ShaderCatalogRow: View {
    let issue: JSONValue

    var body: some View {
        DisclosureGroup(issue["title"]?.stringValue ?? "Issue") {
            VStack(alignment: .leading, spacing: 4) {
                Text("id: \(issue["id"]?.stringValue ?? "")")
                    .font(.system(.caption2, design: .monospaced))
                    .foregroundStyle(.secondary)
                Text(issue["summary"]?.stringValue ?? "").font(.caption)
                Text("Applies to — engines: \(joined(issue["engines"])) • APIs: \(joined(issue["graphics_apis"])) • backends: \(joined(issue["backends"]))")
                    .font(.caption2).foregroundStyle(.secondary)
                Text("Symptom patterns: \(joined(issue["symptom_patterns"]))")
                    .font(.system(.caption2, design: .monospaced))
                    .foregroundStyle(.secondary)
                list("Likely causes", issue["likely_causes"]?.arrayValue ?? [])
                list("Diagnostic steps", issue["diagnostic_steps"]?.arrayValue ?? [])
                list("Candidate mitigations (unverified)", issue["candidate_mitigations"]?.arrayValue ?? [])
                list("Evidence basis", issue["evidence_basis"]?.arrayValue ?? [])
            }
            .padding(.top, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func joined(_ v: JSONValue?) -> String {
        (v?.arrayValue ?? []).compactMap { $0.stringValue }.joined(separator: ", ")
    }

    @ViewBuilder
    private func list(_ title: String, _ items: [JSONValue]) -> some View {
        if !items.isEmpty {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.caption).bold()
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    Text("• \(item.stringValue ?? "")").font(.caption2).foregroundStyle(.secondary)
                }
            }
        }
    }
}
