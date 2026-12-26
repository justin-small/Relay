import CryptoKit
import Foundation

struct Reply {
    var status: Int
    var type: String
    var policy: String?
    var body: Data
}

/// Short requests to Relay on the local network. Each throws when Relay is out of reach.
enum Http {
    private static let textMax = 4 * 1024 * 1024
    private static let imageMax = 64 * 1024 * 1024

    static let session: URLSession = {
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 4
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        config.urlCache = nil
        config.httpCookieStorage = nil
        config.waitsForConnectivity = false
        return URLSession(configuration: config, delegate: NoRedirects(), delegateQueue: nil)
    }()

    private final class NoRedirects: NSObject, URLSessionTaskDelegate {
        func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                        newRequest request: URLRequest) async -> URLRequest? { nil }
    }

    private static func send(_ request: URLRequest, max: Int) async throws -> Reply {
        let (bytes, response) = try await session.bytes(for: request)
        guard let http = response as? HTTPURLResponse, http.expectedContentLength <= Int64(max) else {
            bytes.task.cancel()
            throw URLError(.dataLengthExceedsMaximum)
        }
        var body = Data()
        for try await byte in bytes {
            body.append(byte)
            if body.count > max {
                bytes.task.cancel()
                throw URLError(.dataLengthExceedsMaximum)
            }
        }
        return Reply(status: http.statusCode, type: http.value(forHTTPHeaderField: "Content-Type") ?? "",
                     policy: http.value(forHTTPHeaderField: "Content-Security-Policy"), body: body)
    }

    static func get(_ url: URL) async throws -> Reply { try await send(URLRequest(url: url), max: textMax) }

    static func post(_ url: URL, _ json: [String: Any]) async throws -> Reply {
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: json)
        return try await send(request, max: textMax)
    }

    /// A picture that is not one of Relay's uploaded files, or could not be kept.
    static func picture(_ url: URL) async throws -> Data {
        let (data, response) = try await session.data(from: url)
        guard (response as? HTTPURLResponse)?.statusCode == 200, data.count <= imageMax else { throw URLError(.badServerResponse) }
        return data
    }

    /// Download to `into` through a file beside it, asking `room` first with the size. The name's first 64 characters are
    /// the SHA-256 of the content, so a download that was cut short or changed on the way is thrown away.
    static func download(_ url: URL, into: URL, room: @escaping @Sendable (Int64) -> Bool) async throws -> Bool {
        let part = into.appendingPathExtension("part")
        guard FileManager.default.createFile(atPath: part.path, contents: nil) else { return false }
        defer { try? FileManager.default.removeItem(at: part) }
        let writer = Writer(file: try FileHandle(forWritingTo: part), room: room)
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 15
        config.urlCache = nil
        let session = URLSession(configuration: config, delegate: writer, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }
        let task = session.dataTask(with: url)
        let sha = try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { done in
                writer.done = done
                task.resume()
            }
        } onCancel: { task.cancel() }
        guard let sha, sha == into.lastPathComponent.prefix(64) else { return false }
        try FileManager.default.moveItem(at: part, to: into)
        return true
    }

    /// Writes a download as it comes. The session calls it on one queue, one call at a time.
    private final class Writer: NSObject, URLSessionDataDelegate, @unchecked Sendable {
        private let file: FileHandle
        private let room: @Sendable (Int64) -> Bool
        private var sha = SHA256()
        private var refused = false
        private var broken: Error?
        var done: CheckedContinuation<String?, Error>?

        init(file: FileHandle, room: @escaping @Sendable (Int64) -> Bool) {
            self.file = file
            self.room = room
        }

        func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
            let size = response.expectedContentLength
            refused = (response as? HTTPURLResponse)?.statusCode != 200 || size < 0 || !room(size)
            completionHandler(refused ? .cancel : .allow)
        }

        func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
            do {
                try file.write(contentsOf: data)
                sha.update(data: data)
            } catch {
                broken = error
                dataTask.cancel()
            }
        }

        func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
            try? file.close()
            let done = done
            self.done = nil
            if refused {
                done?.resume(returning: nil)
            } else if let error = broken ?? error {
                done?.resume(throwing: error)
            } else {
                done?.resume(returning: sha.finalize().map { String(format: "%02x", $0) }.joined())
            }
        }
    }
}
