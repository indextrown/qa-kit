import XCTest

final class LoginTests: XCTestCase {
    func testLogin() {
        let app = XCUIApplication()
        app.buttons["LoginViewController.loginButton"].tap()
        XCTAssertTrue(app.staticTexts["HomeViewController.titleBar"].exists)
    }
}
