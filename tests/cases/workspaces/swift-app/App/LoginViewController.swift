import UIKit

// 로그인 화면
final class LoginViewController: BaseViewController {
    private let titleLabel = UILabel()
    private let emailField: UITextField = {
        let field = UITextField()
        return field
    }()
    lazy var loginButton = UIButton(type: .system)
    @IBOutlet private weak var footerView: FooterView!
    private let headerView = HeaderView().then {
        $0.backgroundColor = .red
    }
    var count: Int = 0
    var computed: UIView {
        return UIView()
    }
    var observed: UILabel? {
        didSet { print("changed") }
    }
    static let shared = UILabel()
    class var other: UILabel { UILabel() }
    let map = MapView(frame: .zero)
    let closure: (Int) -> Void = { _ in }
    let models: [UIView] = []
    let text = "class Fake: UIView { let fakeLabel = UILabel() }"
    let interpolated = "\(String(describing: 1)) }"
    /* class Hidden: UIView { let hiddenLabel = UILabel() } /* nested */ */
    let _privateView = UIView()
    let json = """
    { "a": { "b": 1 }
    """
    let sdkButton: SDKButton = SDKButton()
    let generic: Box<UILabel> = Box()
    let optionalView: UIStackView? = nil

    func setup() {
        let localLabel = UILabel()
        if true { let nested = UIButton() }
    }
}

extension LoginViewController {
    var extra: UIView { UIView() }
}
