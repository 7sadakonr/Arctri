import Cocoa
import WebKit

// MARK: - Window Drag Strip
final class DragStripView: NSView {
    override func mouseDown(with event: NSEvent) {
        window?.performDrag(with: event)
    }
    override var mouseDownCanMoveWindow: Bool { true }
}

// MARK: - Main Application Delegate
final class InstallerDelegate: NSObject, NSApplicationDelegate, WKScriptMessageHandler, WKNavigationDelegate {
    private var window: NSWindow!
    private var webView: WKWebView!
    private var destinationDir: URL = URL(fileURLWithPath: "/Applications", isDirectory: true)
    private var isInstalling = false
    private var installedAppURL: URL?
    private var payloadBytes: Int64 = 332 * 1024 * 1024

    private var payloadAppURL: URL {
        Bundle.main.resourceURL!.appendingPathComponent("payload/Arctri.app", isDirectory: true)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        setupMainMenu()
        setupWindow()
        loadUI()
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        return true
    }

    // MARK: - Standard macOS Menu (Cmd+Q / Cmd+W / Cmd+M)
    private func setupMainMenu() {
        let mainMenu = NSMenu()
        let appMenuItem = NSMenuItem()
        mainMenu.addItem(appMenuItem)
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "Quit Arctri Installer", action: #selector(handleQuit), keyEquivalent: "q")
        appMenuItem.submenu = appMenu

        let windowMenuItem = NSMenuItem()
        mainMenu.addItem(windowMenuItem)
        let windowMenu = NSMenu(title: "Window")
        windowMenu.addItem(withTitle: "Close", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        windowMenu.addItem(withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        windowMenuItem.submenu = windowMenu

        NSApp.mainMenu = mainMenu
    }

    @objc private func handleQuit() {
        if isInstalling { return }
        NSApp.terminate(nil)
    }

    // MARK: - Native Window + WKWebView
    private func setupWindow() {
        let size = NSSize(width: 704, height: 436)
        let rect = NSRect(origin: .zero, size: size)
        let style: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .fullSizeContentView]

        window = NSWindow(contentRect: rect, styleMask: style, backing: .buffered, defer: false)
        window.title = "Install Arctri"
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.isMovableByWindowBackground = true
        window.isReleasedWhenClosed = false
        window.backgroundColor = NSColor(name: nil) { appearance in
            let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            return isDark
                ? NSColor(srgbRed: 0.039, green: 0.039, blue: 0.039, alpha: 1.0) // #0a0a0a, the app's --ad-bg
                : NSColor(srgbRed: 0.929, green: 0.929, blue: 0.929, alpha: 1.0) // #ededed
        }

        // Disable zoom button for clean fixed installer proportions
        window.standardWindowButton(.zoomButton)?.isEnabled = false

        let config = WKWebViewConfiguration()
        config.userContentController.add(self, name: "installer")
        config.preferences.setValue(false, forKey: "developerExtrasEnabled")

        webView = WKWebView(frame: rect, configuration: config)
        webView.autoresizingMask = [.width, .height]
        webView.navigationDelegate = self
        webView.setValue(false, forKey: "drawsBackground")

        let container = NSView(frame: rect)
        container.autoresizingMask = [.width, .height]
        container.addSubview(webView)

        // Top 40pt drag strip (starts to the right of macOS traffic lights so buttons stay clickable)
        let dragStrip = DragStripView(frame: NSRect(x: 78, y: size.height - 40, width: size.width - 78, height: 40))
        dragStrip.autoresizingMask = [.width, .minYMargin]
        container.addSubview(dragStrip)

        window.contentView = container
        window.center()
        window.makeKeyAndOrderFront(nil)
    }

    private func loadUI() {
        guard let resURL = Bundle.main.resourceURL else { return }
        let uiDir = resURL.appendingPathComponent("ui", isDirectory: true)
        let htmlURL = uiDir.appendingPathComponent("index.html")
        webView.loadFileURL(htmlURL, allowingReadAccessTo: uiDir)
    }

    // MARK: - WKNavigationDelegate
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        pushInitialState()
    }

    // MARK: - JS Bridge
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let body = message.body as? [String: Any],
              let action = body["action"] as? String else { return }

        switch action {
        case "install":
            startInstall()
        case "chooseFolder":
            chooseDestinationFolder()
        case "openApp":
            openInstalledApp()
        case "quit":
            if !isInstalling { NSApp.terminate(nil) }
        default:
            break
        }
    }

    private func sendToUI(_ payload: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let json = String(data: data, encoding: .utf8) else { return }
        DispatchQueue.main.async { [weak self] in
            self?.webView.evaluateJavaScript("window.__installerEvent && window.__installerEvent(\(json));", completionHandler: nil)
        }
    }

    private func readMeta() -> [String: Any] {
        guard let resURL = Bundle.main.resourceURL else { return [:] }
        let metaURL = resURL.appendingPathComponent("ui/installer-meta.json")
        guard let data = try? Data(contentsOf: metaURL),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return [:] }
        return obj
    }

    private func readInstalledVersion(in dir: URL) -> String? {
        let plistURL = dir.appendingPathComponent("Arctri.app/Contents/Info.plist")
        guard let dict = NSDictionary(contentsOf: plistURL) else { return nil }
        return dict["CFBundleShortVersionString"] as? String
    }

    private func pushInitialState() {
        let meta = readMeta()
        if let bytes = meta["installBytes"] as? NSNumber {
            payloadBytes = max(bytes.int64Value, 1)
        }
        let existingVersion = readInstalledVersion(in: destinationDir)
        var payload: [String: Any] = [
            "type": "init",
            "version": meta["version"] as? String ?? Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "",
            "arch": meta["arch"] as? String ?? "arm64",
            "installSizeLabel": meta["installSizeLabel"] as? String ?? "332 MB",
            "destinationDir": destinationDir.path,
            "hasPayload": FileManager.default.fileExists(atPath: payloadAppURL.path)
        ]
        if let existingVersion = existingVersion {
            payload["existingVersion"] = existingVersion
        }
        sendToUI(payload)
    }

    private func chooseDestinationFolder() {
        if isInstalling { return }
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.canCreateDirectories = true
        panel.directoryURL = destinationDir
        panel.prompt = "Choose"
        panel.message = "Select where to install Arctri.app"
        panel.beginSheetModal(for: window) { [weak self] response in
            guard let self = self, response == .OK, let url = panel.url else { return }
            self.destinationDir = url
            let existingVersion = self.readInstalledVersion(in: url)
            var event: [String: Any] = [
                "type": "destination",
                "destinationDir": url.path
            ]
            if let existingVersion = existingVersion {
                event["existingVersion"] = existingVersion
            }
            self.sendToUI(event)
        }
    }

    // MARK: - Installation Engine
    private func startInstall() {
        guard !isInstalling else { return }
        guard FileManager.default.fileExists(atPath: payloadAppURL.path) else {
            sendToUI(["type": "error", "message": "Bundled Arctri.app payload is missing from this installer."])
            return
        }

        isInstalling = true
        let destDir = destinationDir
        let targetApp = destDir.appendingPathComponent("Arctri.app", isDirectory: true)
        let stagingApp = destDir.appendingPathComponent(".Arctri.app.installing", isDirectory: true)
        let backupApp = destDir.appendingPathComponent(".Arctri.app.previous", isDirectory: true)
        let sourceApp = payloadAppURL
        let expectedBytes = payloadBytes

        sendToUI(["type": "progress", "percent": 4, "phase": "Checking running processes"])

        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self = self else { return }

            do {
                // 1. Gracefully quit running Arctri if present
                self.quitRunningArctri()
                self.sendToUI(["type": "progress", "percent": 10, "phase": "Preparing destination"])

                let fm = FileManager.default
                let writable = fm.isWritableFile(atPath: destDir.path)

                if writable {
                    try self.installDirectly(
                        sourceApp: sourceApp,
                        targetApp: targetApp,
                        stagingApp: stagingApp,
                        backupApp: backupApp,
                        expectedBytes: expectedBytes
                    )
                } else {
                    self.sendToUI(["type": "progress", "percent": 18, "phase": "Waiting for administrator permission"])
                    try self.installWithAdminPrompt(
                        sourceApp: sourceApp,
                        destDir: destDir,
                        targetApp: targetApp
                    )
                }

                // 3. Verify installed bundle
                self.sendToUI(["type": "progress", "percent": 96, "phase": "Verifying Arctri.app"])
                let execPath = targetApp.appendingPathComponent("Contents/MacOS/Arctri").path
                guard fm.isExecutableFile(atPath: execPath) else {
                    throw NSError(domain: "ArctriInstaller", code: 4, userInfo: [
                        NSLocalizedDescriptionKey: "Arctri.app finished copying, but the app executable could not be verified."
                    ])
                }

                // Best-effort clear quarantine attribute on installed bundle
                self.clearQuarantine(at: targetApp)

                // Arctri's commands in the agents found here (best-effort: a failure here never fails the install)
                self.sendToUI(["type": "progress", "percent": 98, "phase": "Adding Arctri commands to your agents"])
                let skills = self.installAgentSkills(app: targetApp)

                self.installedAppURL = targetApp
                self.isInstalling = false
                self.sendToUI(["type": "progress", "percent": 100, "phase": "Installed"])
                var done: [String: Any] = [
                    "type": "done",
                    "appPath": targetApp.path
                ]
                if let skills = skills { done["skills"] = skills }
                self.sendToUI(done)
            } catch {
                self.isInstalling = false
                let message = error.localizedDescription.isEmpty
                    ? "Installation could not be completed."
                    : error.localizedDescription
                self.sendToUI(["type": "error", "message": message])
            }
        }
    }

    private func quitRunningArctri() {
        let running = NSRunningApplication.runningApplications(withBundleIdentifier: "dev.arctri.app")
        guard !running.isEmpty else { return }
        for app in running {
            app.terminate()
        }
        let deadline = Date().addingTimeInterval(3.0)
        while Date() < deadline {
            if running.allSatisfy({ $0.isTerminated }) { break }
            Thread.sleep(forTimeInterval: 0.1)
        }
    }

    private func installDirectly(
        sourceApp: URL,
        targetApp: URL,
        stagingApp: URL,
        backupApp: URL,
        expectedBytes: Int64
    ) throws {
        let fm = FileManager.default
        if fm.fileExists(atPath: stagingApp.path) {
            try fm.removeItem(at: stagingApp)
        }
        if fm.fileExists(atPath: backupApp.path) {
            try fm.removeItem(at: backupApp)
        }

        sendToUI(["type": "progress", "percent": 14, "phase": "Copying Arctri.app"])

        // Use /usr/bin/ditto to preserve Electron framework symlinks, permissions, and signatures faithfully
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
        proc.arguments = [sourceApp.path, stagingApp.path]
        let stderrPipe = Pipe()
        proc.standardError = stderrPipe
        try proc.run()

        // Track real copied bytes while ditto runs
        while proc.isRunning {
            let copied = Self.directorySize(at: stagingApp)
            let ratio = min(Double(copied) / Double(max(expectedBytes, 1)), 1.0)
            let pct = 14 + Int(ratio * 76.0)
            sendToUI(["type": "progress", "percent": min(pct, 90), "phase": "Copying Arctri.app"])
            Thread.sleep(forTimeInterval: 0.12)
        }
        proc.waitUntilExit()

        guard proc.terminationStatus == 0 else {
            let errData = stderrPipe.fileHandleForReading.readDataToEndOfFile()
            let errText = String(data: errData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            try? fm.removeItem(at: stagingApp)
            throw NSError(domain: "ArctriInstaller", code: Int(proc.terminationStatus), userInfo: [
                NSLocalizedDescriptionKey: errText.isEmpty ? "Failed to copy Arctri.app to \(targetApp.deletingLastPathComponent().path)." : errText
            ])
        }

        sendToUI(["type": "progress", "percent": 92, "phase": "Updating Applications"])

        // Atomic-style swap with rollback if needed
        var hadExisting = false
        if fm.fileExists(atPath: targetApp.path) {
            hadExisting = true
            try fm.moveItem(at: targetApp, to: backupApp)
        }
        do {
            try fm.moveItem(at: stagingApp, to: targetApp)
        } catch {
            if hadExisting, fm.fileExists(atPath: backupApp.path) {
                try? fm.moveItem(at: backupApp, to: targetApp)
            }
            try? fm.removeItem(at: stagingApp)
            throw error
        }
        if hadExisting {
            try? fm.removeItem(at: backupApp)
        }
    }

    private func installWithAdminPrompt(sourceApp: URL, destDir: URL, targetApp: URL) throws {
        func shQuote(_ s: String) -> String {
            "'" + s.replacingOccurrences(of: "'", with: "'\\''") + "'"
        }
        let staging = destDir.appendingPathComponent(".Arctri.app.installing").path
        let cmd = [
            "rm -rf \(shQuote(staging))",
            "/usr/bin/ditto \(shQuote(sourceApp.path)) \(shQuote(staging))",
            "rm -rf \(shQuote(targetApp.path))",
            "mv \(shQuote(staging)) \(shQuote(targetApp.path))",
            "/usr/bin/xattr -dr com.apple.quarantine \(shQuote(targetApp.path)) 2>/dev/null || true"
        ].joined(separator: " && ")

        let escaped = cmd
            .replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\"", with: "\\\"")
        let script = "do shell script \"\(escaped)\" with administrator privileges"

        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        proc.arguments = ["-e", script]
        let stderrPipe = Pipe()
        proc.standardError = stderrPipe
        try proc.run()
        proc.waitUntilExit()

        guard proc.terminationStatus == 0 else {
            let errData = stderrPipe.fileHandleForReading.readDataToEndOfFile()
            let errText = String(data: errData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if errText.contains("-128") || errText.lowercased().contains("canceled") {
                throw NSError(domain: "ArctriInstaller", code: 128, userInfo: [
                    NSLocalizedDescriptionKey: "Administrator authorization was canceled."
                ])
            }
            throw NSError(domain: "ArctriInstaller", code: Int(proc.terminationStatus), userInfo: [
                NSLocalizedDescriptionKey: errText.isEmpty ? "Administrator installation failed." : errText
            ])
        }
    }

    /// Runs the installed app without a window to put Arctri's commands in Claude Code, Codex and Antigravity, wherever they are on this
    /// computer (the app looks with the person's login shell). Returns `{claude, codex, antigravity}` states, or nil when it did not answer.
    private func installAgentSkills(app: URL) -> [String: String]? {
        let proc = Process()
        proc.executableURL = app.appendingPathComponent("Contents/MacOS/Arctri")
        proc.arguments = ["--install-agent-skills"]
        let out = Pipe()
        proc.standardOutput = out
        proc.standardError = Pipe()
        do { try proc.run() } catch { return nil }
        // the app ends itself after 150 s at most; this is the installer's own limit
        let deadline = Date().addingTimeInterval(170)
        var data = Data()
        let reader = DispatchQueue(label: "arctri.installer.skills")
        let finished = DispatchSemaphore(value: 0)
        reader.async {
            data = out.fileHandleForReading.readDataToEndOfFile()
            finished.signal()
        }
        if finished.wait(timeout: .now() + deadline.timeIntervalSinceNow) == .timedOut {
            proc.terminate()
            return nil
        }
        proc.waitUntilExit()
        guard let line = String(data: data, encoding: .utf8)?
            .split(separator: "\n").last(where: { $0.hasPrefix("{") }),
              let json = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: String]
        else { return nil }
        return json
    }

    private func clearQuarantine(at url: URL) {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/xattr")
        proc.arguments = ["-dr", "com.apple.quarantine", url.path]
        proc.standardOutput = Pipe()
        proc.standardError = Pipe()
        try? proc.run()
        proc.waitUntilExit()
    }

    private static func directorySize(at url: URL) -> Int64 {
        let fm = FileManager.default
        guard let enumerator = fm.enumerator(
            at: url,
            includingPropertiesForKeys: [.fileSizeKey, .isRegularFileKey],
            options: [],
            errorHandler: nil
        ) else { return 0 }
        var total: Int64 = 0
        for case let fileURL as URL in enumerator {
            guard let values = try? fileURL.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey]),
                  values.isRegularFile == true,
                  let size = values.fileSize else { continue }
            total += Int64(size)
        }
        return total
    }

    private func openInstalledApp() {
        let url = installedAppURL ?? destinationDir.appendingPathComponent("Arctri.app", isDirectory: true)
        let config = NSWorkspace.OpenConfiguration()
        config.activates = true
        NSWorkspace.shared.openApplication(at: url, configuration: config) { _, _ in
            DispatchQueue.main.async {
                NSApp.terminate(nil)
            }
        }
    }
}

// MARK: - Entry Point
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = InstallerDelegate()
app.delegate = delegate
app.run()
