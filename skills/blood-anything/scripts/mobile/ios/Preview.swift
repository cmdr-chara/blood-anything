import UIKit
import WebKit

@main
final class Preview: UIResponder, UIApplicationDelegate {
    var window: UIWindow?
    var observer: NSKeyValueObservation?
    func application(_ application: UIApplication,
                     didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]?) -> Bool {
        let w = UIWindow(frame: UIScreen.main.bounds)
        let controller = UIViewController()
        let browser = WKWebView(frame: .zero)
        controller.view = browser
        w.rootViewController = controller
        window = w
        w.makeKeyAndVisible()
        observer = browser.observe(\.title, options: [.new]) { web, _ in
            if web.title == "BA_PASS" {
                let base = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
                try? Data("pass".utf8).write(to: base.appendingPathComponent("preview.ok"))
            }
        }
        let html = Bundle.main.url(forResource: "index", withExtension: "html")!
        browser.loadFileURL(html, allowingReadAccessTo: html)
        return true
    }
}
