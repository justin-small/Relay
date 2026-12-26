import Foundation
import Network

/// Finds Relays on the network by the service they announce for caption panels (`native/relay-server/src/net/announce.rs`).
/// Its TXT entry `signage.screens` is the port screens are served on.
@MainActor
final class Finder {
    private static let service = "_relay-captions._tcp"
    private let found: ([RelayServer]) -> Void
    private var browser: NWBrowser?
    private var relays: [NWEndpoint: RelayServer] = [:]
    private var asking: [NWEndpoint: NWConnection] = [:]

    init(_ found: @escaping ([RelayServer]) -> Void) { self.found = found }

    func start() {
        guard browser == nil else { return }
        let fresh = NWBrowser(for: .bonjourWithTXTRecord(type: Self.service, domain: nil), using: .tcp)
        fresh.browseResultsChangedHandler = { [weak self] results, _ in
            MainActor.assumeIsolated { self?.changed(results) }
        }
        fresh.start(queue: .main)
        browser = fresh
    }

    func stop() {
        browser?.cancel()
        browser = nil
        asking.values.forEach { $0.cancel() }
        asking = [:]
        relays = [:]
    }

    private func tell() { found(relays.values.sorted { ($0.name, $0.address.host) < ($1.name, $1.address.host) }) }

    private func changed(_ results: Set<NWBrowser.Result>) {
        let here = Set(results.map(\.endpoint))
        for gone in relays.keys where !here.contains(gone) { relays[gone] = nil }
        for (gone, connection) in asking where !here.contains(gone) {
            connection.cancel()
            asking[gone] = nil
        }
        for result in results where asking[result.endpoint] == nil { resolve(result) }
        tell()
    }

    /// Relay answers to its address, not to the name it announces, and only a connection says what the address is.
    private func resolve(_ result: NWBrowser.Result) {
        let to = result.endpoint
        let options = NWProtocolTCP.Options()
        options.connectionTimeout = 5
        let using = NWParameters(tls: nil, tcp: options)
        (using.defaultProtocolStack.internetProtocol as? NWProtocolIP.Options)?.version = .v4
        let connection = NWConnection(to: to, using: using)
        asking[to] = connection
        connection.stateUpdateHandler = { [weak self, weak connection] state in
            MainActor.assumeIsolated {
                guard let self, let connection, self.asking[to] === connection else { return }
                switch state {
                case .ready:
                    if case .hostPort(let host, let port)? = connection.currentPath?.remoteEndpoint { self.add(result, host, port) }
                    connection.cancel()
                    self.asking[to] = nil
                case .failed, .waiting:
                    connection.cancel()
                    self.asking[to] = nil
                default:
                    break
                }
            }
        }
        connection.start(queue: .main)
    }

    private func add(_ result: NWBrowser.Result, _ host: NWEndpoint.Host, _ viewer: NWEndpoint.Port) {
        guard case .bonjour(let said) = result.metadata, case .service(let service, _, _, _) = result.endpoint else { return }
        // An address may carry the interface it was reached by ("192.168.1.20%en0").
        let ip = String("\(host)".prefix { $0 != "%" })
        let port = said["signage.screens"].flatMap(Int.init) ?? defaultPort
        let name = said["name"].flatMap { $0.isEmpty ? nil : $0 } ?? service
        relays[result.endpoint] = RelayServer(name: name, address: Address(host: ip, port: port), id: said["id"] ?? "", viewer: Int(viewer.rawValue))
        tell()
    }
}
