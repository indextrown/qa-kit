import UIKit

/// 머리 영역
final class HeaderView: UIView {
    let titleLabel = UILabel()
    let closeButton = UIButton()
    let badge = BadgeView()
}

class BadgeView: UIView {
    let countLabel = UILabel()
}

final class FooterView: UIView {
    let versionLabel = UILabel()
}

final class LoopAView: UIView {
    let other = LoopBView()
}

final class LoopBView: UIView {
    let back = LoopAView()
    let label = UILabel()
}

public final class Outer: UIView {
    let innerView = Inner()

    final class Inner: UIView {
        let deep = UILabel()
    }
}

@MainActor open class Annotated: UIControl {
    var `default`: UIButton = UIButton()
    var repeatButton = UIButton()
}
