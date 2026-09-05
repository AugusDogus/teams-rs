import Foundation

// The parent holds the write end of stdin open for the capture's lifetime.
// Watch it independently of stdout, including while the source picker is idle.
func monitorParentLifetime() {
    DispatchQueue.global(qos: .utility).async {
        var byte: UInt8 = 0
        while true {
            let count = read(STDIN_FILENO, &byte, 1)
            if count == 0 { exit(0) }
            if count < 0 && errno != EINTR { exit(1) }
        }
    }
}
