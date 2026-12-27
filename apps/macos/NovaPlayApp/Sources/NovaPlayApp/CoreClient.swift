import Foundation

actor CoreClient {
    private var process: Process?
    private var stdinPipe: Pipe?
    private var stdoutPipe: Pipe?
    private var buffer = Data()
    private var pending: [String: CheckedContinuation<IPCResponse, Error>] = [:]
    private var readerTask: Task<Void, Never>?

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
        let corePath = Self.resolveCorePath()
        guard FileManager.default.isExecutableFile(atPath: corePath) else {
            throw CoreError.coreNotFound(corePath)
        }

        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: corePath)
        proc.environment = ProcessInfo.processInfo.environment

        let inPipe = Pipe()
        let outPipe = Pipe()
        let errPipe = Pipe()
        proc.standardInput = inPipe
        proc.standardOutput = outPipe
        proc.standardError = errPipe

        try proc.run()

        self.process = proc
        self.stdinPipe = inPipe
        self.stdoutPipe = outPipe
        self.buffer = Data()

        let handle = outPipe.fileHandleForReading
        readerTask = Task { [weak self] in
            do {
                for try await byte in handle.bytes {
                    await self?.consume(byte: byte)
                }
            } catch {
                // stream ended
            }
            await self?.finishAllWithExit()
        }
    }

    private func consume(byte: UInt8) {
        if byte == 10 { // newline
            let line = buffer
            buffer = Data()
            guard !line.isEmpty else { return }
            guard let resp = try? JSONDecoder().decode(IPCResponse.self, from: line) else { return }
            if let cont = pending.removeValue(forKey: resp.id) {
                cont.resume(returning: resp)
            }
        } else {
            buffer.append(byte)
        }
    }

    private func finishAllWithExit() {
        for (_, cont) in pending {
            cont.resume(throwing: CoreError.coreExited)
        }
        pending.removeAll()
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
        readerTask?.cancel()
        if let process, process.isRunning { process.terminate() }
        process = nil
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
        // Fallback to the known workspace location on this dev machine.
        let fallback = NSHomeDirectory() + "/Portfolio/nova-play/target/debug/nova-core"
        return fm.isExecutableFile(atPath: fallback) ? fallback : NSHomeDirectory() + "/nova-play/target/debug/nova-core"
    }
}

struct IPCRequestEnvelope: Codable {
    let id: String
    let version: String
    let method: String
    let params: [String: JSONValue]
}
