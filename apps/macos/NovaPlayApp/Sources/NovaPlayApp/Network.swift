import SwiftUI
import AppKit
import UniformTypeIdentifiers

// MARK: - File reading helper

private func readBoundedJSONObject(_ url: URL, maxBytes: Int = 2 * 1024 * 1024) throws -> [String: Any] {
    let values = try url.resourceValues(forKeys: [.fileSizeKey])
    if let size = values.fileSize, size > maxBytes {
        throw NSError(domain: "NovaPlay", code: 1, userInfo: [NSLocalizedDescriptionKey: "File is too large (limit \(maxBytes / 1024) KB)"])
    }
    let data = try Data(contentsOf: url)
    guard data.count <= maxBytes else {
        throw NSError(domain: "NovaPlay", code: 1, userInfo: [NSLocalizedDescriptionKey: "File is too large (limit \(maxBytes / 1024) KB)"])
    }
    guard let obj = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
        throw NSError(domain: "NovaPlay", code: 2, userInfo: [NSLocalizedDescriptionKey: "File must contain a JSON object"])
    }
    return obj
}

// MARK: - AppModel: Compatibility Network actions (Phase 7)

extension AppModel {
    func refreshNetwork() async {
        do {
            let pRes = try await core.call(method: "network.list_passports")
            let profRes = try await core.call(method: "network.list_profiles")
            let kRes = try await core.call(method: "network.trusted_keys")
            passports = pRes["passports"]?.arrayValue ?? []
            communityProfiles = profRes["profiles"]?.arrayValue ?? []
            trustedKeys = kRes["keys"]?.arrayValue ?? []
        } catch {
            self.error = error.localizedDescription
        }
    }

    /// Exports a sealed Compatibility Passport from a stored report. Returns the
    /// passport object and a suggested filename; the caller writes the file
    /// (NSSavePanel) so nova-core never touches arbitrary user paths.
    func exportPassport(reportID: String, includeHost: Bool) async -> (passport: JSONValue, filename: String)? {
        error = nil
        do {
            let res = try await core.call(method: "network.export_passport", params: [
                "report_id": reportID,
                "include_host": includeHost
            ])
            let filename = res["suggested_filename"]?.stringValue ?? "nova-play-passport.json"
            lastExportedPassport = res
            status = "Compatibility Passport generated (SHA-256 sealed)"
            await refreshNetwork()
            return (res["passport"] ?? .null, filename)
        } catch {
            self.error = error.localizedDescription
            status = "Passport export failed"
            return nil
        }
    }

    func importPassport(from url: URL) async {
        error = nil
        do {
            let obj = try readBoundedJSONObject(url)
            let res = try await core.call(method: "network.import_passport", params: ["passport": obj])
            lastImportedPassport = res
            status = res["already_cached"]?.boolValue == true
                ? "Passport verified (already in local cache)"
                : "Passport verified and cached locally"
            await refreshNetwork()
        } catch {
            self.error = error.localizedDescription
            status = "Passport import rejected"
        }
    }

    func deletePassport(id: String) async {
        error = nil
        do {
            _ = try await core.call(method: "network.delete_passport", params: ["id": id])
            if lastExportedPassport?["passport"]?["id"]?.stringValue == id { lastExportedPassport = nil }
            if lastImportedPassport?["passport"]?["id"]?.stringValue == id { lastImportedPassport = nil }
            status = "Passport removed from local cache"
            await refreshNetwork()
        } catch {
            self.error = error.localizedDescription
            status = "Remove passport failed"
        }
    }

    func importProfile(from url: URL) async {
        error = nil
        do {
            let obj = try readBoundedJSONObject(url)
            let res = try await core.call(method: "network.import_profile", params: ["profile": obj])
            lastImportedProfile = res
            let trust = res["trust"]?["trust_level"]?.stringValue ?? "unverified"
            status = "Community profile imported — trust: \(trust)"
            await refreshNetwork()
        } catch {
            self.error = error.localizedDescription
            status = "Community profile import rejected"
        }
    }

    func deleteProfile(id: String) async {
        error = nil
        do {
            _ = try await core.call(method: "network.delete_profile", params: ["id": id])
            if lastImportedProfile?["profile"]?["id"]?.stringValue == id { lastImportedProfile = nil }
            status = "Community profile removed from local cache"
            await refreshNetwork()
        } catch {
            self.error = error.localizedDescription
            status = "Remove profile failed"
        }
    }

    func addTrustedKey(publicKeyHex: String, label: String) async {
        error = nil
        let key = publicKeyHex.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !key.isEmpty else {
            error = "Public key (hex) is required"
            return
        }
        var params: [String: Any] = ["public_key_hex": key]
        let trimmedLabel = label.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmedLabel.isEmpty { params["label"] = trimmedLabel }
        do {
            let res = try await core.call(method: "network.add_trusted_key", params: params)
            let updated = Int(res["profiles_updated"]?.doubleValue ?? 0)
            let already = res["already_present"]?.boolValue == true
            status = already
                ? "Key already trusted (\(updated) cached profile(s) re-evaluated)"
                : "Key trusted (\(updated) cached profile(s) re-evaluated)"
            await refreshNetwork()
        } catch {
            self.error = error.localizedDescription
            status = "Trust key failed"
        }
    }

    func removeTrustedKey(keyID: String) async {
        error = nil
        do {
            let res = try await core.call(method: "network.remove_trusted_key", params: ["key_id": keyID])
            let updated = Int(res["profiles_updated"]?.doubleValue ?? 0)
            status = "Key removed from trusted list (\(updated) cached profile(s) re-evaluated)"
            await refreshNetwork()
        } catch {
            self.error = error.localizedDescription
            status = "Remove trusted key failed"
        }
    }
}

// MARK: - Shared small views

struct PillLabel: View {
    let text: String
    var body: some View {
        Text(text)
            .font(.caption2)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(.quaternary)
            .clipShape(Capsule())
    }
}

// MARK: - Compatibility Network root view

enum NetworkTab: String, CaseIterable, Identifiable {
    case passports = "Passports"
    case profiles = "Community Profiles"
    case keys = "Trusted Keys"
    var id: String { rawValue }
}

struct NetworkView: View {
    @ObservedObject var model: AppModel
    @State private var tab: NetworkTab = .passports

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Compatibility Network").font(.title2).bold()
                Spacer()
                Button("Refresh") { Task { await model.refreshNetwork() } }
            }
            .padding(.horizontal).padding(.top).padding(.bottom, 6)

            Text("Local-first, offline exchange: Compatibility Passports (SHA-256 sealed) and optional community profiles (Ed25519 signatures, verified against your local trusted-key list). There is no sync server, no account, and no telemetry.")
                .font(.caption).foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal).padding(.bottom, 8)

            Picker("Mode", selection: $tab) {
                ForEach(NetworkTab.allCases) { t in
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
                    case .passports: PassportsTab(model: model)
                    case .profiles: CommunityProfilesTab(model: model)
                    case .keys: TrustedKeysTab(model: model)
                    }
                }
                .padding()
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}

// MARK: - Passports tab

struct PassportsTab: View {
    @ObservedObject var model: AppModel
    @State private var selectedReportID: String? = nil
    @State private var includeHost = true
    @State private var exportMessage = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            GroupBox("Export Compatibility Passport") {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Builds a portable JSON passport from a stored diagnostic report and its linked game fingerprint. The passport is sealed with a canonical SHA-256 digest and cached locally with provenance.")
                        .font(.caption).foregroundStyle(.secondary)
                    Picker("Stored diagnostic report", selection: $selectedReportID) {
                        Text("Select a report").tag(Optional<String>.none)
                        ForEach(model.reports) { r in
                            Text("\(r.gameName) — \(r.status) — \(String(r.createdAt.prefix(19)))")
                                .tag(Optional(r.id))
                        }
                    }
                    Toggle("Include host summary (exporter's Mac: model, GPU, macOS, memory)", isOn: $includeHost)
                    HStack {
                        Button("Export Passport...") {
                            guard let rid = selectedReportID else {
                                exportMessage = "Select a report first."
                                return
                            }
                            Task { await exportPassport(reportID: rid) }
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(selectedReportID == nil)

                        Button("Import Passport...") {
                            Task {
                                if let url = pickJSONFile(message: "Select a Compatibility Passport JSON file.") {
                                    await model.importPassport(from: url)
                                }
                            }
                        }
                        Text("Passports are not signed: the digest detects edits, it does not prove who created the file.")
                            .font(.caption2).foregroundStyle(.secondary)
                    }
                    if !exportMessage.isEmpty {
                        Text(exportMessage).font(.caption).foregroundStyle(.secondary)
                    }
                }
                .padding(.top, 4)
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            if let res = model.lastExportedPassport, let p = res["passport"] {
                PassportSummaryCard(
                    title: "Last Export",
                    passport: p,
                    digest: res["digest"]?.stringValue ?? "",
                    notes: (res["notes"]?.arrayValue ?? []).compactMap { $0.stringValue },
                    badges: ["origin: export", "sealed: sha256"]
                )
            }

            if let res = model.lastImportedPassport, let p = res["passport"] {
                PassportSummaryCard(
                    title: "Last Import — Integrity Verified",
                    passport: p,
                    digest: res["digest"]?.stringValue ?? "",
                    notes: (res["verification"]?["notes"]?.arrayValue ?? []).compactMap { $0.stringValue },
                    badges: ["integrity verified", "not signed", "origin: import"]
                )
            }

            GroupBox("Local Passport Cache (\(model.passports.count))") {
                if model.passports.isEmpty {
                    Text("No passports cached. Export one from a stored report or import a passport JSON file.")
                        .font(.caption).foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(Array(model.passports.enumerated()), id: \.offset) { _, entry in
                            PassportCacheRow(entry: entry) {
                                Task { await model.deletePassport(id: entry["id"]?.stringValue ?? "") }
                            }
                        }
                    }
                    .padding(.top, 4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }

    @MainActor
    private func exportPassport(reportID: String) async {
        guard let result = await model.exportPassport(reportID: reportID, includeHost: includeHost) else {
            exportMessage = model.error ?? "Export failed"
            return
        }
        do {
            let dict = try model.jsonObject(from: result.passport)
            let data = try JSONSerialization.data(withJSONObject: dict, options: [.prettyPrinted, .sortedKeys])
            let panel = NSSavePanel()
            panel.allowedContentTypes = [.json]
            panel.nameFieldStringValue = result.filename
            panel.prompt = "Save"
            let response = await withCheckedContinuation { (cont: CheckedContinuation<NSApplication.ModalResponse, Never>) in
                panel.begin { cont.resume(returning: $0) }
            }
            if response == .OK, let url = panel.url {
                try data.write(to: url, options: .atomic)
                exportMessage = "Passport saved to \(url.path)"
            } else {
                exportMessage = "Save cancelled (passport remains in the local cache)."
            }
        } catch {
            exportMessage = "Error saving passport: \(error.localizedDescription)"
        }
    }
}

struct PassportSummaryCard: View {
    let title: String
    let passport: JSONValue
    let digest: String
    let notes: [String]
    let badges: [String]

    var body: some View {
        let game = passport["game"] ?? .null
        let diag = passport["diagnostic"] ?? .null
        let host = passport["host"] ?? .null
        let evidenceCount = diag["evidence"]?.arrayValue?.count ?? 0
        let warningsCount = diag["warnings"]?.arrayValue?.count ?? 0
        let blockersCount = diag["blockers"]?.arrayValue?.count ?? 0
        let tested = diag["execution_tested"]?.boolValue == true ? "yes" : "no"

        GroupBox(title) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    ForEach(badges, id: \.self) { PillLabel(text: $0) }
                    Spacer()
                    Text(String((passport["created_at"]?.stringValue ?? "").prefix(19)))
                        .font(.caption2).foregroundStyle(.secondary)
                }
                Text("\(game["name"]?.stringValue ?? "?") — \(diag["status"]?.stringValue ?? "?")").font(.headline)
                Text(diag["verdict"]?.stringValue ?? "").font(.caption)
                Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 3) {
                    GridRow {
                        Text("Fingerprint").font(.caption2).foregroundStyle(.secondary)
                        Text(game["fingerprint_sha256"]?.stringValue ?? "?")
                            .font(.system(.caption2, design: .monospaced)).textSelection(.enabled)
                    }
                    GridRow {
                        Text("Engine / arch").font(.caption2).foregroundStyle(.secondary)
                        Text("\(game["engine"]?.stringValue ?? "unknown") / \(game["arch"]?.stringValue ?? "unknown")").font(.caption2)
                    }
                    GridRow {
                        Text("SHA-256 digest").font(.caption2).foregroundStyle(.secondary)
                        Text(digest).font(.system(.caption2, design: .monospaced)).textSelection(.enabled)
                    }
                    if let modelName = host["model_name"]?.stringValue, !modelName.isEmpty {
                        GridRow {
                            Text("Exporter host").font(.caption2).foregroundStyle(.secondary)
                            Text("\(modelName) • \(host["cpu_arch"]?.stringValue ?? "?") • \(host["gpu_name"]?.stringValue ?? "?") • macOS \(host["macos_version"]?.stringValue ?? "?")")
                                .font(.caption2)
                        }
                    }
                }
                Text("Evidence items: \(evidenceCount) • warnings: \(warningsCount) • blockers: \(blockersCount) • execution tested: \(tested)")
                    .font(.caption2).foregroundStyle(.secondary)
                ForEach(Array(notes.prefix(5).enumerated()), id: \.offset) { _, n in
                    Text("• \(n)").font(.caption2).foregroundStyle(.secondary)
                }
            }
            .padding(.top, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

struct PassportCacheRow: View {
    let entry: JSONValue
    let onDelete: () -> Void

    var body: some View {
        let passport = entry["passport"] ?? .null
        let diag = passport["diagnostic"] ?? .null
        let origin = entry["origin"]?.stringValue == "export" ? "exported" : "imported"
        let tested = diag["execution_tested"]?.boolValue == true ? "yes" : "no"
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(entry["game_name"]?.stringValue ?? "Unknown game").font(.subheadline).bold()
                PillLabel(text: origin)
                Spacer()
                Text(String((entry["created_at"]?.stringValue ?? "").prefix(19)))
                    .font(.caption2).foregroundStyle(.secondary)
                Button("Remove", role: .destructive) { onDelete() }.controlSize(.small)
            }
            Text("\(diag["status"]?.stringValue ?? "?") • confidence \(diag["confidence"]?.stringValue ?? "?") • execution tested: \(tested)")
                .font(.caption).foregroundStyle(.secondary)
            Text("fingerprint \(String((entry["game_fingerprint"]?.stringValue ?? "").prefix(16)))… • digest \(String((entry["digest"]?.stringValue ?? "").prefix(16)))… • report \(entry["report_id"]?.stringValue ?? "—")")
                .font(.system(.caption2, design: .monospaced)).foregroundStyle(.secondary)
            DisclosureGroup("Passport JSON") {
                ScrollView(.horizontal) {
                    Text(passport.prettyPrinted())
                        .font(.system(.caption2, design: .monospaced))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(.top, 4)
            }
            .font(.caption2)
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.25))
        .clipShape(RoundedRectangle(cornerRadius: 6))
    }
}

// MARK: - Community Profiles tab

struct CommunityProfilesTab: View {
    @ObservedObject var model: AppModel
    @State private var filterText = ""

    private var filteredProfiles: [JSONValue] {
        let q = filterText.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return model.communityProfiles }
        return model.communityProfiles.filter { p in
            let name = (p["game_name"]?.stringValue ?? "").lowercased()
            let fp = (p["game_fingerprint"]?.stringValue ?? "").lowercased()
            let outcome = (p["outcome"]?.stringValue ?? "").lowercased()
            let trust = (p["trust_level"]?.stringValue ?? "").lowercased()
            return name.contains(q) || fp.contains(q) || outcome.contains(q) || trust.contains(q)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            GroupBox("Import Community Profile") {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Community profiles are optional, user-submitted reports about a game fingerprint: outcome, runtime, backend, notes and evidence. An unsigned profile is cached as 'unverified'; a signed profile with a valid Ed25519 signature is 'signature_verified'; only a signature from a key in your local trusted-key list becomes 'trusted_key'. Trust never means the claims are true or apply to your Mac.")
                        .font(.caption).foregroundStyle(.secondary)
                    HStack {
                        Button("Import Profile...") {
                            Task {
                                if let url = pickJSONFile(message: "Select a NOVA PLAY community profile JSON file.") {
                                    await model.importProfile(from: url)
                                }
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        TextField("Filter cached profiles (game, fingerprint, outcome, trust)", text: $filterText)
                            .frame(maxWidth: 360)
                    }
                }
                .padding(.top, 4)
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            if let imported = model.lastImportedProfile,
               let profile = imported["profile"],
               let trust = imported["trust"] {
                ImportedProfileCard(imported: imported, profile: profile, trust: trust)
            }

            GroupBox("Cached Community Profiles (\(filteredProfiles.count) of \(model.communityProfiles.count))") {
                if filteredProfiles.isEmpty {
                    Text(model.communityProfiles.isEmpty
                         ? "No community profiles cached. Import a profile JSON file shared by a tester."
                         : "No cached profile matches the filter.")
                        .font(.caption).foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(Array(filteredProfiles.enumerated()), id: \.offset) { _, entry in
                            CommunityProfileRow(entry: entry) {
                                Task { await model.deleteProfile(id: entry["id"]?.stringValue ?? "") }
                            }
                        }
                    }
                    .padding(.top, 4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }
}

struct ImportedProfileCard: View {
    let imported: JSONValue
    let profile: JSONValue
    let trust: JSONValue

    var body: some View {
        let notes = (trust["notes"]?.arrayValue ?? []).compactMap { $0.stringValue }
        let already = imported["already_cached"]?.boolValue == true
        let replaced = imported["replaced_different_content"]?.boolValue == true
        let sig = profile["signature"]
        GroupBox("Last Import") {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    PillLabelRow(
                        badges: [
                            "signature: \(trust["signature_status"]?.stringValue ?? "unsigned")",
                            "trust: \(trust["trust_level"]?.stringValue ?? "unverified")",
                            already ? "already cached" : "newly cached"
                        ] + (replaced ? ["replaced different content"] : [])
                    )
                    Spacer()
                    if let keyID = trust["key_id"]?.stringValue, !keyID.isEmpty {
                        Text("key_id: \(keyID)").font(.system(.caption2, design: .monospaced)).foregroundStyle(.secondary)
                    }
                }
                Text("\(profile["game"]?["name"]?.stringValue ?? "?") — outcome: \(profile["outcome"]?.stringValue ?? "?") • execution tested: \(profile["execution_tested"]?.boolValue == true ? "yes" : "no") • confidence: \(profile["confidence"]?.stringValue ?? "?")")
                    .font(.caption).bold()
                if let sig, let pub = sig["public_key_hex"]?.stringValue, !pub.isEmpty {
                    Text("Signing key (public, hex): \(pub)")
                        .font(.system(.caption2, design: .monospaced))
                        .textSelection(.enabled)
                }
                ForEach(Array(notes.enumerated()), id: \.offset) { _, n in
                    Text("• \(n)").font(.caption2).foregroundStyle(.secondary)
                }
            }
            .padding(.top, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

struct PillLabelRow: View {
    let badges: [String]
    var body: some View {
        HStack(spacing: 6) {
            ForEach(badges, id: \.self) { PillLabel(text: $0) }
        }
    }
}

struct CommunityProfileRow: View {
    let entry: JSONValue
    let onDelete: () -> Void

    var body: some View {
        let profile = entry["profile"] ?? .null
        let trust = entry["trust"] ?? .null
        let notes = (trust["notes"]?.arrayValue ?? []).compactMap { $0.stringValue }
        let evidence = (profile["evidence"]?.arrayValue ?? []).compactMap { $0.stringValue }
        let tested = entry["execution_tested"]?.boolValue == true ? "yes" : "no"
        let outcome = entry["outcome"]?.stringValue ?? profile["outcome"]?.stringValue ?? "Unknown"
        let sig = profile["signature"]

        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(profile["game"]?["name"]?.stringValue ?? entry["game_name"]?.stringValue ?? "Unknown game")
                    .font(.subheadline).bold()
                PillLabel(text: outcome)
                PillLabel(text: "confidence: \(profile["confidence"]?.stringValue ?? "?")")
                PillLabel(text: "execution tested: \(tested)")
                Spacer()
                Button("Remove", role: .destructive) { onDelete() }.controlSize(.small)
            }
            HStack(spacing: 6) {
                PillLabel(text: "trust: \(entry["trust_level"]?.stringValue ?? "unverified")")
                PillLabel(text: "signature: \(entry["signature_status"]?.stringValue ?? "unsigned")")
                if let keyID = entry["key_id"]?.stringValue, !keyID.isEmpty {
                    PillLabel(text: "key: \(keyID)")
                }
                Spacer()
                Text("imported \(String((entry["imported_at"]?.stringValue ?? "").prefix(19)))")
                    .font(.caption2).foregroundStyle(.secondary)
            }
            Text("Runtime: \(profile["runtime"]?.stringValue ?? "—") • backend: \(profile["graphics_backend"]?.stringValue ?? "—") • macOS \(profile["macos_version"]?.stringValue ?? "—") • \(profile["hardware"]?.stringValue ?? "")")
                .font(.caption).foregroundStyle(.secondary)
            DisclosureGroup("Details, evidence & trust notes") {
                VStack(alignment: .leading, spacing: 4) {
                    if let author = profile["author"]?.stringValue, !author.isEmpty {
                        Text("Author (self-declared): \(author)").font(.caption)
                    }
                    Text("Fingerprint: \(profile["game"]?["fingerprint_sha256"]?.stringValue ?? "?")")
                        .font(.system(.caption2, design: .monospaced)).textSelection(.enabled)
                    Text("Profile hash: \(entry["profile_hash"]?.stringValue ?? "?")")
                        .font(.system(.caption2, design: .monospaced)).textSelection(.enabled)
                    if let sig, let pub = sig["public_key_hex"]?.stringValue, !pub.isEmpty {
                        Text("Signing key: \(sig["key_id"]?.stringValue ?? "?") — \(pub)")
                            .font(.system(.caption2, design: .monospaced)).textSelection(.enabled)
                    }
                    if let notesText = profile["notes"]?.stringValue, !notesText.isEmpty {
                        Text("Notes: \(notesText)").font(.caption)
                    }
                    if evidence.isEmpty {
                        Text("Evidence: none supplied").font(.caption2).foregroundStyle(.secondary)
                    } else {
                        ForEach(Array(evidence.enumerated()), id: \.offset) { _, e in
                            Text("• evidence: \(e)").font(.caption2).foregroundStyle(.secondary)
                        }
                    }
                    ForEach(Array(notes.enumerated()), id: \.offset) { _, n in
                        Text("• \(n)").font(.caption2).foregroundStyle(.secondary)
                    }
                }
                .padding(.top, 4)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .font(.caption2)
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.25))
        .clipShape(RoundedRectangle(cornerRadius: 6))
    }
}

// MARK: - Trusted Keys tab

struct TrustedKeysTab: View {
    @ObservedObject var model: AppModel
    @State private var publicKeyHex = ""
    @State private var label = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            GroupBox("Trust a Community Signing Key") {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Paste the Ed25519 public key (64 hex chars) of a profile signer you decide to trust. Keys live only in your local database. Trusting a key authenticates who signed a profile; it does not prove the claims are true or that the profile applies to your Mac. Adding or removing a key re-evaluates cached profiles immediately.")
                        .font(.caption).foregroundStyle(.secondary)
                    TextField("Public key (64 hex chars)", text: $publicKeyHex)
                        .font(.system(.caption, design: .monospaced))
                    TextField("Label (optional, e.g. 'NOVA community key')", text: $label)
                    HStack {
                        Button("Trust Key") {
                            Task {
                                await model.addTrustedKey(publicKeyHex: publicKeyHex, label: label)
                                if model.error == nil {
                                    publicKeyHex = ""
                                    label = ""
                                }
                            }
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(publicKeyHex.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        Text("Signing keys are created outside the app with the nova-network-sign developer CLI, so private keys never pass through IPC or the database.")
                            .font(.caption2).foregroundStyle(.secondary)
                    }
                }
                .padding(.top, 4)
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            GroupBox("Local Trusted Keys (\(model.trustedKeys.count))") {
                if model.trustedKeys.isEmpty {
                    Text("No trusted keys yet. Signed profiles stay at 'signature_verified' until you trust their signing key.")
                        .font(.caption).foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(Array(model.trustedKeys.enumerated()), id: \.offset) { _, key in
                            VStack(alignment: .leading, spacing: 4) {
                                HStack(spacing: 6) {
                                    Text(key["label"]?.stringValue ?? "Unnamed key").font(.subheadline).bold()
                                    PillLabel(text: "key_id: \(key["key_id"]?.stringValue ?? "?")")
                                    Spacer()
                                    Button("Remove", role: .destructive) {
                                        Task { await model.removeTrustedKey(keyID: key["key_id"]?.stringValue ?? "") }
                                    }.controlSize(.small)
                                }
                                Text(key["public_key_hex"]?.stringValue ?? "")
                                    .font(.system(.caption2, design: .monospaced))
                                    .textSelection(.enabled)
                                Text("Added \(String((key["added_at"]?.stringValue ?? "").prefix(19)))")
                                    .font(.caption2).foregroundStyle(.secondary)
                            }
                            .padding(8)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(.quaternary.opacity(0.25))
                            .clipShape(RoundedRectangle(cornerRadius: 6))
                        }
                    }
                    .padding(.top, 4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }
}
