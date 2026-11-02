import AppKit

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

let args = CommandLine.arguments
if args.dropFirst().first == "segment" {
    do {
        try runSegmentation()
        exit(0)
    } catch {
        fail("Camera background segmentation stopped: \(error.localizedDescription)")
    }
}
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let controller: NSObject
switch args.dropFirst().first {
case "login" where args.count == 3:
    controller = Login(cookieURL: URL(fileURLWithPath: args[2]))
case "screen":
    monitorParentLifetime()
    controller = ScreenCapture()
default:
    fail("Expected login <cookie-file>, screen, or segment.")
}
app.activate(ignoringOtherApps: true)
app.run()
withExtendedLifetime(controller) {}
