import XCTest

@MainActor
final class StoreTests: XCTestCase {
    private let app = XCUIApplication(bundleIdentifier: "com.relay.crew")

    private func capture(_ name: String) {
        // The primary screen can be the inactive outer display on iPhone Duo.
        for (index, screen) in XCUIScreen.screens.enumerated() {
            let attachment = XCTAttachment(screenshot: screen.screenshot())
            attachment.name = index == 0 ? name : "\(name)-display\(index)"
            attachment.lifetime = .keepAlways
            add(attachment)
        }
    }

    private func tab(_ name: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", name + ", tab,")).firstMatch
    }

    private func checkHome() {
        let day = app.staticTexts["Your day"].firstMatch
        XCTAssertTrue(day.waitForExistence(timeout: 5))
        XCTAssertTrue(day.isHittable)
        if app.frame.width >= 580 {
            let plan = app.staticTexts["Full plan"].firstMatch
            XCTAssertTrue(plan.isHittable)
            XCTAssertGreaterThan(plan.frame.minX, day.frame.maxX)
            XCTAssertLessThanOrEqual(plan.frame.maxX, app.frame.maxX)
        }
    }

    func testDemo() {
        continueAfterFailure = false
        let device = XCUIDevice.shared
        device.orientation = .portrait
        defer { device.orientation = .portrait }
        app.launch()
        let demo = app.buttons["Try the demo"]
        let notice = app.buttons["Got it"]
        if demo.waitForExistence(timeout: 5) {
            if !demo.isHittable { app.swipeUp() }
            demo.tap()
        }
        // A demo session survives a relaunch in SecureStore.
        let sample = NSPredicate(format: "label BEGINSWITH %@", "This is a notification from your team lead")
        XCTAssertTrue(app.staticTexts.matching(sample).firstMatch.waitForExistence(timeout: 10))
        XCTAssertTrue(notice.waitForExistence(timeout: 10))
        notice.tap()
        checkHome()
        capture("Home")
        let checkIn = app.buttons["Check in"]
        if !checkIn.isHittable { app.swipeUp() }
        checkIn.tap()
        let arrival = NSPredicate(format: "label BEGINSWITH %@", "Checked in ")
        XCTAssertTrue(app.staticTexts.matching(arrival).firstMatch.waitForExistence(timeout: 5))
        XCTAssertFalse(XCUIApplication(bundleIdentifier: "com.apple.springboard").alerts.firstMatch.exists)
        tab("Checklist").tap()
        XCTAssertTrue(app.staticTexts["Sound check"].firstMatch.waitForExistence(timeout: 5))
        capture("Checklist")
        tab("Files").tap()
        XCTAssertTrue(app.textFields.firstMatch.waitForExistence(timeout: 5))
        capture("Files")
        tab("Talk").tap()
        app.buttons["Join the intercom"].tap()
        XCTAssertTrue(app.buttons["Leave the intercom"].waitForExistence(timeout: 5))
        capture("Talk")
        app.buttons["Leave the intercom"].tap()
        tab("Chat").tap()
        let field = app.textFields.firstMatch
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        capture("Chat")
        field.tap()
        let draft = "42"
        field.typeText(draft)
        XCTAssertEqual(field.value as? String, draft)
        // The window, not the app element: on iOS 27 the app element keeps its portrait size.
        let window = app.windows.firstMatch
        let size = window.frame.size
        device.orientation = .landscapeLeft
        XCTAssertTrue(window.wait(for: \.frame.size.width, toEqual: size.height, timeout: 5))
        XCTAssertEqual(field.value as? String, draft)
        capture("RotatedDraft")
        device.orientation = .portrait
        XCTAssertTrue(window.wait(for: \.frame.size.width, toEqual: size.width, timeout: 5))
        XCTAssertEqual(field.value as? String, draft)
    }
}
