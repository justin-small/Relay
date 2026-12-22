import CryptoKit
import ExpoModulesCore
import Foundation

private let maxBody = 8 * 1024 * 1024
private let maxFile = 60 * 1024 * 1024
private let maxUpload = 25 * 1024 * 1024
/// Given instead of a fingerprint: check the certificate the ordinary way.
let systemTrust = "system"

struct RequestOptions: Record {
  @Field var url: String = ""
  @Field var method: String = "GET"
  @Field var headers: [String: String] = [:]
  @Field var body: String? = nil
  @Field var fingerprint: String = ""
}

public class RelayPinnedHttpModule: Module {
  /// Open connections by the id the app gave. Only touched on `linksQueue`.
  private var links: [Int: PinnedLink] = [:]
  private let linksQueue = DispatchQueue(label: "relay.pinned.links")

  public func definition() -> ModuleDefinition {
    Name("RelayPinnedHttp")

    Events("onLink")

    AsyncFunction("open") { (id: Int, options: RequestOptions, socket: Bool) in
      var options = options
      // A WebSocket address is the same host over TLS.
      if options.url.lowercased().hasPrefix("wss://") { options.url = "https://" + options.url.dropFirst(6) }
      guard let request = makeRequest(options), self.links.count < 16 else {
        return self.sendEvent("onLink", ["id": id, "type": "close", "code": 1006, "reason": ""])
      }
      let link = PinnedLink(pin: options.fingerprint) { [weak self] event in
        var event = event
        event["id"] = id
        self?.sendEvent("onLink", event)
        if event["type"] as? String == "close" { self?.linksQueue.async { self?.links[id] = nil } }
      }
      self.links[id] = link
      link.open(request, socket: socket)
    }.runOnQueue(linksQueue)

    AsyncFunction("send") { (id: Int, text: String) in
      self.links[id]?.send(text: text)
    }.runOnQueue(linksQueue)

    AsyncFunction("sendBinary") { (id: Int, base64: String) in
      if let data = Data(base64Encoded: base64) { self.links[id]?.send(data: data) }
    }.runOnQueue(linksQueue)

    AsyncFunction("close") { (id: Int, code: Int, reason: String) in
      self.links[id]?.close(code: code, reason: reason)
    }.runOnQueue(linksQueue)

    OnDestroy {
      self.linksQueue.sync { self.links.values.forEach { $0.close(code: 1001, reason: "") } }
    }

    AsyncFunction("request") { (options: RequestOptions, promise: Promise) in
      guard let request = makeRequest(options) else {
        return promise.reject("ERR_URL", "That is not an HTTPS address.")
      }
      run(request, pin: options.fingerprint, promise: promise) { data, response, _ in
        guard data.count <= maxBody else { return promise.reject("ERR_TOO_BIG", "Relay sent too much.") }
        promise.resolve([
          "status": response.statusCode,
          "headers": lowercased(response),
          "body": String(decoding: data, as: UTF8.self),
        ])
      }
    }

    AsyncFunction("download") { (options: RequestOptions, fileName: String, promise: Promise) in
      guard let request = makeRequest(options) else {
        return promise.reject("ERR_URL", "That is not an HTTPS address.")
      }
      run(request, pin: options.fingerprint, promise: promise) { data, response, _ in
        guard response.statusCode == 200, data.count <= maxFile else {
          return promise.reject("ERR_DOWNLOAD", "Relay did not send that file.")
        }
        let folder = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
          .appendingPathComponent("relay-files", isDirectory: true)
        do {
          try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
          let target = folder.appendingPathComponent((fileName as NSString).lastPathComponent)
          try data.write(to: target, options: [.atomic, .completeFileProtection])
          promise.resolve(target.absoluteString)
        } catch {
          promise.reject("ERR_DOWNLOAD", "The file could not be kept on this phone.")
        }
      }
    }

    AsyncFunction("upload") { (options: RequestOptions, fileUri: String, promise: Promise) in
      guard var request = makeRequest(options), let file = URL(string: fileUri), file.isFileURL,
        let body = try? Data(contentsOf: file, options: .mappedIfSafe), body.count <= maxUpload
      else { return promise.reject("ERR_UPLOAD", "That file cannot be sent.") }
      request.httpBody = body
      request.timeoutInterval = 60
      run(request, pin: options.fingerprint, promise: promise) { data, response, _ in
        guard data.count <= maxBody else { return promise.reject("ERR_TOO_BIG", "Relay sent too much.") }
        promise.resolve([
          "status": response.statusCode,
          "headers": lowercased(response),
          "body": String(decoding: data, as: UTF8.self),
        ])
      }
    }

    // For pairing by hand: reads the certificate's fingerprint so the person can compare it. Sends nothing.
    AsyncFunction("fingerprint") { (url: String, promise: Promise) in
      var options = RequestOptions()
      options.url = url
      options.method = "HEAD"
      guard let request = makeRequest(options) else {
        return promise.reject("ERR_URL", "That is not an HTTPS address.")
      }
      run(request, pin: nil, promise: promise) { _, _, seen in promise.resolve(seen) }
    }
  }
}

private func makeRequest(_ options: RequestOptions) -> URLRequest? {
  guard let url = URL(string: options.url), url.scheme?.lowercased() == "https" else { return nil }
  var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 12)
  request.httpMethod = options.method
  request.httpShouldHandleCookies = false
  for (name, value) in options.headers { request.setValue(value, forHTTPHeaderField: name) }
  request.httpBody = options.body.map { Data($0.utf8) }
  return request
}

private func lowercased(_ response: HTTPURLResponse) -> [String: String] {
  var out: [String: String] = [:]
  for (key, value) in response.allHeaderFields { out["\(key)".lowercased()] = "\(value)" }
  return out
}

private func run(
  _ request: URLRequest, pin: String?, promise: Promise,
  done: @escaping (Data, HTTPURLResponse, String) -> Void
) {
  let delegate = PinDelegate(pin: pin)
  let configuration = URLSessionConfiguration.ephemeral
  configuration.httpCookieStorage = nil
  let session = URLSession(configuration: configuration, delegate: delegate, delegateQueue: nil)
  session.dataTask(with: request) { data, response, error in
    if delegate.mismatch {
      promise.reject("ERR_CERT_CHANGED", "Relay's certificate has changed.")
    } else if error == nil, let response = response as? HTTPURLResponse {
      done(data ?? Data(), response, delegate.seen)
    } else {
      promise.reject("ERR_NETWORK", "Relay could not be reached.")
    }
  }.resume()
  session.finishTasksAndInvalidate()
}

private func hex(_ data: Data) -> String { SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined() }

/// What comes before the point in a P-256 public key's SubjectPublicKeyInfo, which is what Relay hashes.
private let p256Header = Data([
  0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01,
  0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
])

/// `pin` is one SHA-256 or several separated by commas: of the certificate, or of its public key, which Relay keeps when it
/// replaces the certificate.
func pinMatches(_ pin: String, _ leaf: SecCertificate) -> Bool {
  let pins = pin.lowercased().split(separator: ",").map(String.init)
  if pins.contains(hex(SecCertificateCopyData(leaf) as Data)) { return true }
  guard let key = SecCertificateCopyKey(leaf), let point = SecKeyCopyExternalRepresentation(key, nil) as Data?, point.count == 65
  else { return false }
  return pins.contains(hex(p256Header + point))
}

/// Trusts the certificate `pin` matches; with no pin it only notes what it sees.
private final class PinDelegate: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
  let pin: String?
  var seen = ""
  var mismatch = false

  init(pin: String?) { self.pin = pin?.lowercased() }

  func urlSession(
    _ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
  ) {
    guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
      let trust = challenge.protectionSpace.serverTrust,
      let leaf = (SecTrustCopyCertificateChain(trust) as? [SecCertificate])?.first
    else { return completionHandler(.cancelAuthenticationChallenge, nil) }
    // Relay's outside address has a certificate from a public authority: the system checks it, name and all.
    if pin == systemTrust { return completionHandler(.performDefaultHandling, nil) }
    seen = hex(SecCertificateCopyData(leaf) as Data)
    if let pin, !pinMatches(pin, leaf) {
      mismatch = true
      return completionHandler(.cancelAuthenticationChallenge, nil)
    }
    completionHandler(.useCredential, URLCredential(trust: trust))
  }

  // A redirect (a sign-in's 303) is the answer itself.
  func urlSession(
    _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void
  ) { completionHandler(nil) }
}
