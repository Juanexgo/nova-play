import SwiftUI

@main
struct NovaPlayApp: App {
    var body: some Scene {
        WindowGroup("NOVA PLAY") {
            ContentView()
        }
        .windowStyle(.titleBar)
        .defaultSize(width: 1200, height: 760)
    }
}
