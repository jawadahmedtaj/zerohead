import Shared
import SwiftUI

/// Everything on the screen is drawn by `mobile/shared`. This only gives it a window.
@main
struct ZeroheadApp: App {
    var body: some Scene {
        WindowGroup {
            SharedScreen().ignoresSafeArea()
        }
    }
}

private struct SharedScreen: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> UIViewController {
        MainViewControllerKt.MainViewController()
    }

    func updateUIViewController(_ controller: UIViewController, context: Context) {}
}
