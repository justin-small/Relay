import CryptoKit
import Foundation

private let maxMessage = 1024 * 1024

/// A connection that stays open: a WebSocket, or an event stream read as it arrives. Trusts only the pinned certificate.
final class PinnedLink: NSObject, URLSessionWebSocketDelegate, URLSessionDataDelegate, @unchecked Sendable {
  private let pin: String
  private let emit: ([String: Any]) -> Void
  private var session: URLSession?
  private var task: URLSessionTask?
  private var done = false
  private let lock = NSLock()

  init(pin: String, emit: @escaping ([String: Any]) -> Void) {
    self.pin = pin.lowercased()
    self.emit = emit
  }

  func open(_ request: URLRequest, socket: Bool) {
    var request = request
    // Both kinds speak at least every half minute, so longer than this is a dead line.
    request.timeoutInterval = 60
    let configuration = URLSessionConfiguration.ephemeral
    configuration.httpCookieStorage = nil
    let session = URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
    self.session = session
    if socket {
      let task = session.webSocketTask(with: request)
      task.maximumMessageSize = maxMessage
      self.task = task
    } else {
      task = session.dataTask(with: request)
    }
    task?.resume()
  }

  func send(text: String) {
    (task as? URLSessionWebSocketTask)?.send(.string(text)) { _ in }
  }

  func send(data: Data) {
    (task as? URLSessionWebSocketTask)?.send(.data(data)) { _ in }
  }

  func close(code: Int, reason: String) {
    if let socket = task as? URLSessionWebSocketTask {
      socket.cancel(with: URLSessionWebSocketTask.CloseCode(rawValue: code) ?? .normalClosure, reason: Data(reason.utf8))
    }
    end(code: code, reason: reason)
    task?.cancel()
  }

  /// Says the connection ended, once.
  private func end(code: Int, reason: String) {
    lock.lock()
    let first = !done
    done = true
    lock.unlock()
    guard first else { return }
    emit(["type": "close", "code": code, "reason": reason])
    session?.finishTasksAndInvalidate()
  }

  private func listen(_ socket: URLSessionWebSocketTask) {
    socket.receive { [weak self] result in
      guard let self, case .success(let message) = result else { return }
      switch message {
      case .string(let text): self.emit(["type": "text", "data": text])
      case .data(let data): self.emit(["type": "binary", "data": data.base64EncodedString()])
      @unknown default: break
      }
      self.listen(socket)
    }
  }

  func urlSession(_ session: URLSession, webSocketTask: URLSessionWebSocketTask, didOpenWithProtocol protocol: String?) {
    emit(["type": "open"])
    listen(webSocketTask)
  }

  func urlSession(
    _ session: URLSession, webSocketTask: URLSessionWebSocketTask,
    didCloseWith closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?
  ) {
    end(code: closeCode.rawValue, reason: reason.map { String(decoding: $0, as: UTF8.self) } ?? "")
  }

  func urlSession(
    _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
  ) {
    let status = (response as? HTTPURLResponse)?.statusCode ?? 0
    guard status == 200 else {
      end(code: status, reason: "refused")
      return completionHandler(.cancel)
    }
    emit(["type": "open"])
    completionHandler(.allow)
  }

  func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
    guard data.count <= maxMessage else { return close(code: 1009, reason: "too big") }
    emit(["type": "binary", "data": data.base64EncodedString()])
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    end(code: 1006, reason: "")
  }

  func urlSession(
    _ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
  ) {
    if pin == systemTrust { return completionHandler(.performDefaultHandling, nil) }
    guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
      let trust = challenge.protectionSpace.serverTrust,
      let leaf = (SecTrustCopyCertificateChain(trust) as? [SecCertificate])?.first,
      SHA256.hash(data: SecCertificateCopyData(leaf) as Data).map({ String(format: "%02x", $0) }).joined() == pin
    else {
      end(code: 1015, reason: "certificate")
      return completionHandler(.cancelAuthenticationChallenge, nil)
    }
    completionHandler(.useCredential, URLCredential(trust: trust))
  }

  func urlSession(
    _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void
  ) { completionHandler(nil) }
}
