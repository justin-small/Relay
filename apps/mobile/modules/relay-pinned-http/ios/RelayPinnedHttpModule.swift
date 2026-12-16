import CryptoKit
import ExpoModulesCore
import Foundation

private let maxBody = 8 * 1024 * 1024
private let maxFile = 60 * 1024 * 1024
private let maxUpload = 25 * 1024 * 1024

struct RequestOptions: Record {
  @Field var url: String = ""
  @Field var method: String = "GET"
  @Field var headers: [String: String] = [:]
  @Field var body: String? = nil
  @Field var fingerprint: String = ""
}

public class RelayPinnedHttpModule: Module {
  public func definition() -> ModuleDefinition {
    Name("RelayPinnedHttp")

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

/// Trusts exactly the certificate whose SHA-256 is `pin`; with no pin it only notes what it sees.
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
    seen = SHA256.hash(data: SecCertificateCopyData(leaf) as Data).map { String(format: "%02x", $0) }.joined()
    if let pin, pin != seen {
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
