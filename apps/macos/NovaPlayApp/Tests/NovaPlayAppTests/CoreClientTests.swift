import Foundation
import Testing
@testable import NovaPlayApp

private func makeCoreScript(_ body: String) throws -> URL {
    let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    let script = directory.appendingPathComponent("mock-core")
    try ("#!/bin/sh\n" + body).write(to: script, atomically: true, encoding: .utf8)
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: script.path)
    return script
}

@Test func coreClientRestartsAfterStop() async throws {
    let script = try makeCoreScript("""
    while IFS= read -r line; do
      id=$(printf '%s' "$line" | /usr/bin/sed -E 's/.*"id":"([^"]+)".*/\\1/')
      printf '{"id":"%s","ok":true,"result":{"pong":true}}\\n' "$id"
    done
    """)
    defer { try? FileManager.default.removeItem(at: script.deletingLastPathComponent()) }
    let client = CoreClient(corePath: script.path)
    let first = try await client.call(method: "core.ping")
    #expect(first["pong"]?.boolValue == true)
    let repeated = try await client.call(method: "core.ping")
    #expect(repeated["pong"]?.boolValue == true)
    await client.stop()
    let second = try await client.call(method: "core.ping")
    #expect(second["pong"]?.boolValue == true)
    await client.stop()
}

@Test func coreClientReportsMalformedResponse() async throws {
    let script = try makeCoreScript("""
    IFS= read -r line
    printf 'invalid response\\n'
    """)
    defer { try? FileManager.default.removeItem(at: script.deletingLastPathComponent()) }
    let client = CoreClient(corePath: script.path)
    do {
        _ = try await client.call(method: "core.ping")
        Issue.record("Expected an invalid response error")
    } catch CoreClient.CoreError.invalidResponse {
        // Expected.
    }
    await client.stop()
}
