import Foundation
import Security

/// What the device remembers between starts.
@MainActor
final class Settings {
    private let store = UserDefaults.standard

    var relay: RelayServer? {
        get { store.data(forKey: "relay").flatMap { try? JSONDecoder().decode(RelayServer.self, from: $0) } }
        set {
            store.set(newValue.flatMap { try? JSONEncoder().encode($0) }, forKey: "relay")
            path = nil
        }
    }

    /// The screen's page, kept so it plays at once at a start, with or without Relay.
    var path: String? {
        get { store.string(forKey: "path") }
        set { store.set(newValue, forKey: "path") }
    }

    /// The same Relay, at another address: the screen stays.
    func moved(to relay: RelayServer) {
        let screen = path
        self.relay = relay
        path = screen
    }

    var pin: String? {
        get { store.string(forKey: "pin") }
        set { store.set(newValue, forKey: "pin") }
    }

    /// What Relay knows this device by. It stays on this device, so a copy restored from a backup is a device of its own.
    private(set) lazy var key: String = {
        let item: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: "relay-signage", kSecAttrAccount as String: "device"]
        var found: CFTypeRef?
        if SecItemCopyMatching(item.merging([kSecReturnData as String: true]) { a, _ in a } as CFDictionary, &found) == errSecSuccess,
           let data = found as? Data, data.count == 32 {
            return String(decoding: data, as: UTF8.self)
        }
        let made = (0..<16).map { _ in String(format: "%02x", UInt8.random(in: 0...255)) }.joined()
        let added = SecItemAdd(item.merging([kSecValueData as String: Data(made.utf8),
                                             kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]) { a, _ in a } as CFDictionary, nil)
        if added != errSecSuccess { NSLog("the device's key could not be kept: \(added)") }
        return made
    }()
}
