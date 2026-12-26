import CryptoKit
import Foundation
import Security

/// Parent paging's own connection. Children's names travel on it, so it is encrypted and goes to one computer only: the one
/// whose certificate made the code that someone compared in Relay before pairing this display.
final class PagingLink: NSObject, URLSessionDelegate, @unchecked Sendable {
    struct Kept: Codable, Equatable {
        /// This display's secret for parent paging. Relay is told it, and knows the display by it.
        var key: String
        var certificate: String?
        var publicKey: String?
        var paired = false
    }

    enum Answer {
        case answered(Int, Json)
        case unreachable
        /// Someone else's certificate. Nothing was sent.
        case changed
    }

    private let lock = NSLock()
    private var held: Kept
    private var refused = false
    private let save: @Sendable (Kept) -> Void
    private var session: URLSession!

    init(_ kept: Kept?, save: @escaping @Sendable (Kept) -> Void) {
        held = kept ?? Kept(key: randomHex())
        self.save = save
        super.init()
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 8
        config.urlCache = nil
        config.httpCookieStorage = nil
        session = URLSession(configuration: config, delegate: self, delegateQueue: nil)
        if kept == nil { save(held) }
    }

    func close() { session.invalidateAndCancel() }

    private func change(_ with: (inout Kept) -> Void) {
        let now = lock.withLock {
            with(&held)
            return held
        }
        save(now)
    }

    /// The code to compare, once Relay's certificate has been seen.
    var code: String {
        let now = lock.withLock { held }
        guard let certificate = now.certificate else { return "" }
        return pairingCode(hex(SHA256.hash(data: Data(pairingWords(certificate: certificate, key: now.key).utf8))))
    }

    /// Start over: a new secret, with whichever certificate is there now.
    func forget() { change { $0 = Kept(key: randomHex()) } }

    func paired() {
        if !lock.withLock({ held.paired }) { change { $0.paired = true } }
    }

    func post(_ host: String, _ port: Int, _ path: String, _ body: [String: Any]) async -> Answer {
        let first = await send(host, port, path, body)
        // Before pairing, another certificate is only a new code to compare, with a secret the first one never heard.
        guard case .changed = first, !lock.withLock({ held.paired }) else { return first }
        forget()
        return await send(host, port, path, body)
    }

    private func send(_ host: String, _ port: Int, _ path: String, _ body: [String: Any]) async -> Answer {
        let key = lock.withLock {
            refused = false
            return held.key
        }
        guard let url = URL(string: Address(host: host, port: port).base.replacingOccurrences(of: "http://", with: "https://") + path) else { return .unreachable }
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try? JSONSerialization.data(withJSONObject: body.merging(["key": key]) { a, _ in a })
        do {
            let (data, response) = try await session.data(for: request)
            return .answered((response as? HTTPURLResponse)?.statusCode ?? 0, Json(data: data))
        } catch {
            return lock.withLock { refused } ? .changed : .unreachable
        }
    }

    func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
        guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust, let trust = challenge.protectionSpace.serverTrust,
              let leaf = (SecTrustCopyCertificateChain(trust) as? [SecCertificate])?.first, let its = SecCertificateCopyKey(leaf),
              let bytes = SecKeyCopyExternalRepresentation(its, nil) else { return (.cancelAuthenticationChallenge, nil) }
        let certificate = hex(SHA256.hash(data: SecCertificateCopyData(leaf) as Data)), publicKey = hex(SHA256.hash(data: bytes as Data))
        let before = lock.withLock { held }
        if before.certificate != certificate {
            // Relay renews its certificate every year with the same key; another key is another computer.
            guard before.certificate == nil || (before.paired && before.publicKey == publicKey) else {
                lock.withLock { refused = true }
                return (.cancelAuthenticationChallenge, nil)
            }
            change {
                $0.certificate = certificate
                $0.publicKey = publicKey
            }
        }
        return (.useCredential, URLCredential(trust: trust))
    }
}

func hex(_ bytes: some Sequence<UInt8>) -> String { bytes.map { String(format: "%02x", $0) }.joined() }

/// 128 bits nobody can guess: Swift's generator is the system's own.
func randomHex() -> String { hex((0..<16).map { _ in UInt8.random(in: 0...255) }) }
