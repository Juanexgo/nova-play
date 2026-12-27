import Foundation

actor CoreClient {
    private let corePathOverride: String?
    private var process: Process?
    private var stdinPipe: Pipe?
    private var sessionID: UUID?
    private var buffer = Data()
    private var pending: [String: CheckedContinuation<IPCResponse, Error>] = [:]
    private var readerTask: Task<Void, Never>?

    init(corePath: String? = nil) {
        self.corePathOverride = corePath
    }

    enum CoreError: LocalizedError {
        case notStarted
        case coreNotFound(String)
        case encodeFailed
        case coreExited
        case invalidResponse
        case remote(String)

        var errorDescription: String? {
            switch self {
            case .notStarted: return "Core not started"
            case .coreNotFound(let p): return "nova-core binary not found. Build it with cargo build -p nova-core. Looked for: \(p)"
            case .encodeFailed: return "Failed to encode request"
            case .coreExited: return "nova-core process exited"
            case .invalidResponse: return "Invalid response from core"
            case .remote(let m): return m
            }
        }
    }

    func start() throws {
        if process?.isRunning == true { return }
        if sessionID != nil { finishSession(error: CoreError.coreExited) }
        let corePath = corePathOverride ?? Self.resolveCorePath()
        guard FileManager.default.isExecutableFile(atPath: corePath) else {
            throw CoreError.coreNotFound(corePath)
        }
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: corePath)
        proc.environment = ProcessInfo.processInfo.environment
        let inPipe = Pipe()
        let outPipe = Pipe()
        proc.standardInput = inPipe
        proc.standardOutput = outPipe
        // Forward diagnostics without leaving an unread pipe.
        proc.standardError = FileHandle.standardError
        try proc.run()

        let id = UUID()
        sessionID = id
        process = proc
        stdinPipe = inPipe
        buffer = Data()
        let handle = outPipe.fileHandleForReading
        readerTask = Task.detached { [weak self] in
            while !Task.isCancelled {
                let chunk = handle.availableData
                if chunk.isEmpty { break }
                await self?.consume(chunk, session: id)
            }
            await self?.readerFinished(session: id)
        }
    }

    private func consume(_ chunk: Data, session: UUID) {
        guard sessionID == session else { return }
        buffer.append(chunk)
        while let newline = buffer.firstIndex(of: 10) {
            let line = Data(buffer[..<newline])
            buffer.removeSubrange(...newline)
            guard !line.isEmpty else { continue }
            guard let response = try? JSONDecoder().decode(IPCResponse.self, from: line) else {
                if let process, process.isRunning { process.terminate() }
                finishSession(error: CoreError.invalidResponse)
                return
            }
            if let continuation = pending.removeValue(forKey: response.id) {
                continuation.resume(returning: response)
            }
        }
    }

    private func readerFinished(session: UUID) {
        guard sessionID == session else { return }
        finishSession(error: CoreError.coreExited)
    }

    private func finishSession(error: Error) {
        sessionID = nil
        readerTask?.cancel()
        readerTask = nil
        process = nil
        stdinPipe = nil
        buffer = Data()
        let waiting = pending
        pending.removeAll()
        for (_, continuation) in waiting {
            continuation.resume(throwing: error)
        }
    }

    func call(method: String, params: [String: Any] = [:]) async throws -> JSONValue {
        let paramsData = try JSONSerialization.data(withJSONObject: params)
        let paramsObj = try JSONDecoder().decode([String: JSONValue].self, from: paramsData)
        return try await call(method: method, json: paramsObj)
    }

    func call(method: String, json params: [String: JSONValue]) async throws -> JSONValue {
        if process?.isRunning != true {
            try start()
        }
        guard let stdinPipe else { throw CoreError.notStarted }

        let id = UUID().uuidString
        let req = IPCRequestEnvelope(id: id, version: "1.0", method: method, params: params)
        let data = try JSONEncoder().encode(req)
        var line = data
        line.append(10)

        let resp: IPCResponse = try await withCheckedThrowingContinuation { cont in
            pending[id] = cont
            do {
                try stdinPipe.fileHandleForWriting.write(contentsOf: line)
            } catch {
                pending.removeValue(forKey: id)
                cont.resume(throwing: error)
            }
        }

        if resp.ok {
            return resp.result ?? .null
        } else {
            throw CoreError.remote(resp.error?.message ?? "Unknown core error")
        }
    }

    func stop() {
        if let process, process.isRunning { process.terminate() }
        finishSession(error: CoreError.coreExited)
    }

    static func resolveCorePath() -> String {
        let env = ProcessInfo.processInfo.environment
        if let p = env["NOVA_CORE_PATH"], !p.isEmpty { return p }
        let fm = FileManager.default
        // Search upward from cwd for a Rust target build of nova-core.
        var search: URL = URL(fileURLWithPath: fm.currentDirectoryPath)
        while true {
            let candidate = search.appendingPathComponent("target/debug/nova-core").path
            if fm.isExecutableFile(atPath: candidate) { return candidate }
            guard let parent = search.deletingLastPathComponent() as URL?,
                  parent.path != search.path else { break }
            search = parent
        }
        return URL(fileURLWithPath: fm.currentDirectoryPath)
            .appendingPathComponent("target/debug/nova-core").path
    }
}

struct IPCRequestEnvelope: Codable {
    let id: String
    let version: String
    let method: String
    let params: [String: JSONValue]
}
