import Foundation

// Auth cookies can arrive before "Stay signed in?" is answered. Only verify
// after returning to Teams, with one attempt in flight and five seconds apart.
struct LoginVerification {
    private var pending = false
    private var lastAttempt: TimeInterval?

    mutating func begin(url: URL?, hasAuth: Bool, now: TimeInterval = ProcessInfo.processInfo.systemUptime) -> Bool {
        guard !pending, hasAuth,
              url?.scheme == "https", url?.host == "teams.cloud.microsoft",
              lastAttempt.map({ now - $0 >= 5 }) ?? true else { return false }
        pending = true
        lastAttempt = now
        return true
    }

    mutating func retry() {
        pending = false
    }
}
