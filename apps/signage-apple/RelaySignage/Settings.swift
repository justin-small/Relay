import Foundation
import Security

/// What the device remembers between starts.
@MainActor
final class Settings {
    private static let ofRelay = ["path", "live", "feeds", "feedRev", "policy"]
    private let store = UserDefaults.standard

    var relay: RelayServer? {
        get { store.data(forKey: "relay").flatMap { try? JSONDecoder().decode(RelayServer.self, from: $0) } }
        set {
            keep(newValue)
            Self.ofRelay.forEach(store.removeObject)
            forget("paging")
        }
    }

    private func keep(_ relay: RelayServer?) { store.set(relay.flatMap { try? JSONEncoder().encode($0) }, forKey: "relay") }

    /// The same Relay, at another address: what this device shows stays.
    func moved(to relay: RelayServer) { keep(relay) }

    /// The screen's page, kept so it plays at once at a start, with or without Relay.
    var path: String? {
        get { store.string(forKey: "path") }
        set { store.set(newValue, forKey: "path") }
    }

    var pin: String? {
        get { store.string(forKey: "pin") }
        set { store.set(newValue, forKey: "pin") }
    }

    /// Whether this device is a live display and not a signage screen.
    var isLive: Bool {
        get { store.bool(forKey: "live") }
        set { store.set(newValue, forKey: "live") }
    }

    /// The feeds of a live display, as Relay writes them.
    var feeds: Data? {
        get { store.data(forKey: "feeds") }
        set { store.set(newValue, forKey: "feeds") }
    }

    /// The last choice made on Relay's Panels page that this device took.
    var feedRev: Int {
        get { store.integer(forKey: "feedRev") }
        set { store.set(newValue, forKey: "feedRev") }
    }

    /// Relay's word on who may change a live display, kept so that a restart without Relay does not unlock it.
    var policy: Data? {
        get { store.data(forKey: "policy") }
        set { store.set(newValue, forKey: "policy") }
    }

    /// How large the words of a live display are; 1 is as made.
    var scale: Double {
        get { store.object(forKey: "scale") as? Double ?? 1 }
        set { store.set(newValue, forKey: "scale") }
    }

    /// Parent paging's secret and the certificate it is for.
    var paging: PagingLink.Kept? {
        get { read("paging").flatMap { try? JSONDecoder().decode(PagingLink.Kept.self, from: $0) } }
        set {
            forget("paging")
            if let data = newValue.flatMap({ try? JSONEncoder().encode($0) }) { write("paging", data) }
        }
    }

    /// What Relay knows this device by. It stays on this device, so a copy restored from a backup is a device of its own.
    private(set) lazy var key = secret("device")
    /// What Relay's Panels page knows a live display by. Relay shows that id to its operators, so it is not the key.
    private(set) lazy var panel = secret("panel")

    // MARK: - the Keychain

    private func item(_ name: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "relay-signage", kSecAttrAccount as String: name]
    }

    private func secret(_ name: String) -> String {
        if let data = read(name), data.count == 32 { return String(decoding: data, as: UTF8.self) }
        let made = randomHex()
        write(name, Data(made.utf8))
        return made
    }

    private func read(_ name: String) -> Data? {
        var found: CFTypeRef?
        guard SecItemCopyMatching(item(name).merging([kSecReturnData as String: true]) { a, _ in a } as CFDictionary, &found) == errSecSuccess else { return nil }
        return found as? Data
    }

    private func write(_ name: String, _ data: Data) {
        let added = SecItemAdd(item(name).merging([kSecValueData as String: data,
                                                   kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]) { a, _ in a } as CFDictionary, nil)
        if added != errSecSuccess { NSLog("the \(name) key could not be kept: \(added)") }
    }

    private func forget(_ name: String) { SecItemDelete(item(name) as CFDictionary) }
}
