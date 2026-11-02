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
/// AppKit sends the standard editing shortcuts (Cmd-A, Cmd-C, ...) to the
/// focused field only through the main menu's key equivalents; without one,
/// the sign-in page's fields ignore them.
func installMainMenu() {
    let menu = NSMenu()
    let appItem = NSMenuItem()
    appItem.submenu = NSMenu()
    appItem.submenu?.addItem(withTitle: "Quit", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
    menu.addItem(appItem)
    let editItem = NSMenuItem()
    let edit = NSMenu(title: "Edit")
    edit.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
    edit.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "Z")
    edit.addItem(.separator())
    edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
    edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
    edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
    edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
    editItem.submenu = edit
    menu.addItem(editItem)
    NSApplication.shared.mainMenu = menu
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let controller: NSObject
switch args.dropFirst().first {
case "login" where args.count == 3:
    installMainMenu()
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
