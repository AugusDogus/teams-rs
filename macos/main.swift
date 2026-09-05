import AppKit

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let args = CommandLine.arguments
let controller: NSObject
switch args.dropFirst().first {
case "login" where args.count == 3:
    controller = Login(cookieURL: URL(fileURLWithPath: args[2]))
case "screen":
    monitorParentLifetime()
    controller = ScreenCapture()
default:
    fail("Expected login <cookie-file> or screen.")
}
app.activate(ignoringOtherApps: true)
app.run()
withExtendedLifetime(controller) {}
