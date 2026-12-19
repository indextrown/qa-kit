//
//  AutoID.swift
//  QAAutoID
//
//  앱 코드를 수정하지 않고 UIView에 accessibilityIdentifier를 자동으로 붙인다.
//  시뮬레이터에서 DYLD_INSERT_LIBRARIES로 주입하거나, 앱에 이 파일을 넣고 start()를 호출해 쓴다.
//
//  ID 규칙 (소유 경로 기반)
//  - VC의 뷰 프로퍼티            : <VC타입>.<프로퍼티>             예) LoginViewController.rootView
//  - VC가 소유한 커스텀 뷰의 자식 : <뷰타입>.<프로퍼티>             예) LoginView.loginButton
//  - 커스텀 뷰 안의 커스텀 뷰 자식 : <상위 ID>.<프로퍼티>           예) LoginView.emailTextField.textField
//  - 소유자를 모르는 커스텀 뷰    : <뷰타입>.<프로퍼티>             예) ShipCell.nameLabel
//  - 셀 자체                      : <셀타입>                        예) ShipCell (여러 개면 index/라벨로 구분)
//  - 탭바 버튼                    : Tab.<탭 첫 화면 VC타입>          예) Tab.SettingsViewController
//  - UIKit 기본 셀                : <목록 ID>.cell / .header / .footer 예) SettingsView.tableView.cell
//  - Collection/TableViewController의 목록 : <VC>.collectionView / <VC>.tableView
//  - 바 버튼 (프로퍼티)           : <VC>.<프로퍼티>                  예) SettingsViewController.saveButton
//  - 바 버튼 (프로퍼티 아님)      : <VC>.nav.left|right.<i>, <VC>.toolbar.<i>
//  - 검색창 입력칸                : <검색창 ID>.textField
//  - 앱이 직접 붙인 ID는 절대 덮어쓰지 않는다.
//

import ObjectiveC
import UIKit

@objc(QAAutoID)
public final class QAAutoID: NSObject {

    private static var started = false
    private static let logEnabled = ProcessInfo.processInfo.environment["QAKIT_AUTOID_LOG"] == "1"

    // 이름의 확실성. strong: 소유자(VC나 상위 뷰)에서 찾은 경로, weak: 소유자를 몰라 타입 이름으로 붙임.
    // weak 이름은 나중에 소유자가 확인되면 strong 이름으로 바뀐다. 반대는 없다.
    private static var autoIDKey: UInt8 = 0      // AutoID가 붙인 ID
    private static var strongKey: UInt8 = 0      // 그 ID가 strong인지
    private static var walkedKey: UInt8 = 0      // 훑은 prefix
    private static var walkedStrongKey: UInt8 = 0
    private static var vcRootKey: UInt8 = 0      // VC가 직접 가진 뷰

    @objc public static func start() {
        guard !started else { return }
        started = true
        swizzle(UIViewController.self,
                #selector(UIViewController.viewDidAppear(_:)),
                #selector(UIViewController.qa_viewDidAppear(_:)))
        swizzle(UIViewController.self,
                #selector(UIViewController.viewDidLayoutSubviews),
                #selector(UIViewController.qa_viewDidLayoutSubviews))
        swizzle(UIView.self,
                #selector(UIView.didMoveToWindow),
                #selector(UIView.qa_didMoveToWindow))
        log("started")
        listenHideKeyboard()
        listenIdle()
        if ProcessInfo.processInfo.environment["QAKIT_PREFS_ELEMENT"] == "1" {
            DispatchQueue.main.async { startPrefsElement() }
        }
        startTouchReports()
    }

    // MARK: - 한가한지 알려 주기 (시나리오 tap 뒤)
    // 실행기가 dev.qakit.idle-ask를 보내면, 화면 전환(transitionCoordinator)과 한 번 도는 애니메이션이 모두 끝난 뒤
    // dev.qakit.idle로 답한다 (최대 2초). 반복 애니메이션(스피너 · 커서 깜빡임)과 끝난 뒤 남겨 둔 애니메이션은 보지 않는다.
    // 접근성 frame은 애니메이션의 끝 자리를 바로 보여 줘서, 앱 밖(실행기)에서는 전환이 끝났는지 알 수 없다.
    static let idleAsk = "dev.qakit.idle-ask"
    static let idleReply = "dev.qakit.idle"

    private static func listenIdle() {
        CFNotificationCenterAddObserver(
            CFNotificationCenterGetDarwinNotifyCenter(), nil,
            { _, _, _, _, _ in
                // 누른 이벤트가 먼저 처리되도록 조금 뒤에 보기 시작
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) {
                    QAAutoID.replyWhenIdle(until: Date().addingTimeInterval(2), calm: 0)
                }
            },
            idleAsk as CFString, nil, .deliverImmediately)
    }

    fileprivate static func replyWhenIdle(until deadline: Date, calm: Int) {
        let calm = isBusy() ? 0 : calm + 1
        if calm >= 2 || Date() >= deadline {   // 두 번 연달아(0.03초 사이) 한가하면
            CFNotificationCenterPostNotification(
                CFNotificationCenterGetDarwinNotifyCenter(), CFNotificationName(idleReply as CFString), nil, nil, true)
            return
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.03) { replyWhenIdle(until: deadline, calm: calm) }
    }

    private static func isBusy() -> Bool {
        for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
            for window in scene.windows where !window.isHidden {
                if let root = window.rootViewController, transitioning(root) { return true }
                if animating(window.layer) { return true }
            }
        }
        return false
    }

    private static func transitioning(_ vc: UIViewController) -> Bool {
        if vc.transitionCoordinator != nil || vc.isBeingPresented || vc.isBeingDismissed { return true }
        if vc.children.contains(where: transitioning) { return true }
        if let presented = vc.presentedViewController, presented.presentingViewController === vc, transitioning(presented) {
            return true
        }
        return false
    }

    private static func animating(_ layer: CALayer) -> Bool {
        for key in layer.animationKeys() ?? [] {
            guard let a = layer.animation(forKey: key) else { continue }
            if a.repeatCount <= 1 && a.repeatDuration == 0 && a.isRemovedOnCompletion { return true }
        }
        return layer.sublayers?.contains(where: animating) ?? false
    }

    // MARK: - 키보드 내리기 (시나리오 hide-keyboard)
    // 실행기(다른 프로세스)가 Darwin 알림을 보내면 앱 안에서 입력 중인 칸을 내려놓는다.
    // XCUITest로는 키보드를 닫는 방법이 없어 Return 같은 키를 눌러 왔는데, Return이 키보드를 닫지 않는 화면
    // (textFieldShouldReturn이 없음)에서는 3초를 기다리고도 그대로였다. 이것은 화면과 상관없이 바로 닫힌다.
    static let hideKeyboardNote = "dev.qakit.hide-keyboard"

    private static func listenHideKeyboard() {
        CFNotificationCenterAddObserver(
            CFNotificationCenterGetDarwinNotifyCenter(), nil,
            { _, _, _, _, _ in
                DispatchQueue.main.async {
                    UIApplication.shared.sendAction(
                        #selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
                    for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
                        scene.windows.forEach { $0.endEditing(true) }
                    }
                }
            },
            hideKeyboardNote as CFString, nil, .deliverImmediately)
    }

    // MARK: - 앱 설정 값 내보내기 (실기기)
    // 실기기에서는 테스트가 앱의 설정(UserDefaults) 파일을 직접 읽을 수 없다.
    // 0.5초마다 앱 설정 중 숫자·글자·참거짓 값을 JSON으로 만들어, 보이지 않는 1×1 요소(QAKit.prefs)의 값으로 둔다.

    private static var prefsView: UIView?

    private static func startPrefsElement() {
        Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { _ in updatePrefsElement() }
        updatePrefsElement()
    }

    private static func updatePrefsElement() {
        guard let window = UIApplication.shared.connectedScenes
            .compactMap({ ($0 as? UIWindowScene)?.windows.first(where: \.isKeyWindow) }).first else { return }
        let view: UIView
        if let existing = prefsView {
            view = existing
        } else {
            view = UIView(frame: CGRect(x: 0, y: 0, width: 1, height: 1))
            view.backgroundColor = .clear
            view.isUserInteractionEnabled = false
            view.isAccessibilityElement = true
            view.accessibilityIdentifier = "QAKit.prefs"
            prefsView = view
        }
        if view.window !== window { window.addSubview(view) }
        window.bringSubviewToFront(view)
        let domain = Bundle.main.bundleIdentifier.flatMap { UserDefaults.standard.persistentDomain(forName: $0) } ?? [:]
        let scalars = domain.filter { _, value in
            value is NSNumber || ((value as? String).map { $0.count <= 200 } ?? false)
        }
        if let data = try? JSONSerialization.data(withJSONObject: scalars, options: [.sortedKeys]),
           let json = String(data: data, encoding: .utf8), view.accessibilityValue != json {
            view.accessibilityValue = json
        }
    }

    // MARK: - 누른 요소 적기 (손으로 기록, 시뮬레이터)
    // qakit이 /tmp/qakit-touch-<udid>/on 파일을 두면, 손가락이 닿을 때마다(UIApplication.sendEvent:) UIKit이 터치를 보낸
    // 뷰에서 위로 가장 가까운 요소(ID가 있거나 접근성 요소인 뷰)를 touch-<pid>-<n>.json으로 적는다. qakit은 단계로 남길
    // 요소를 화면 구조의 좌표로 짐작하지 않고 앱이 실제로 받은 요소로 정한다 (tapflow app-observer.m, MIT와 같은 방식).
    // - 폴더는 qakit이 만든다(0700). 내 것인 진짜 폴더(링크 아님, 남이 못 씀)일 때만 쓴다. 파일은 0600, 다 쓴 뒤 이름을 바꿔 둔다.
    // - 값은 적지 않는다: 입력칸은 라벨 없이 ID만.
    // - 무엇이 눌렸는지는 넘기기 전에 UIKit이 고른 뷰(UITouch.view)로 정한다. 누르는 순간 화면이 바뀌어도 그 뷰예요.
    //   같은 ID를 가진 뷰 수(같은 창, 보이는 것)는 넘긴 뒤 다음 차례에 센다 — 터치 전달을 늦추지 않게.
    private static var touchDir: String?
    private static var touchSeq = 0

    fileprivate struct Touch {
        let view: UIView?
        let window: UIWindow
        let point: CGPoint
        let at: Double
    }

    private static func startTouchReports() {
        guard let udid = ProcessInfo.processInfo.environment["SIMULATOR_UDID"],
              !udid.isEmpty, udid.count <= 64, !udid.contains("/") else { return }
        touchDir = "/tmp/qakit-touch-\(udid)"
        swizzle(UIApplication.self,
                #selector(UIApplication.sendEvent(_:)),
                #selector(UIApplication.qa_sendEvent(_:)))
    }

    /// 적기가 켜져 있나: 폴더가 내 것인 진짜 폴더(링크 아님, 남이 못 씀)이고 그 안에 `on` 파일이 있을 때.
    fileprivate static func touchesOn() -> Bool {
        guard let dir = touchDir else { return false }
        var st = stat()
        guard lstat(dir, &st) == 0, (st.st_mode & S_IFMT) == S_IFDIR,
              st.st_uid == getuid(), (st.st_mode & 0o077) == 0 else { return false }
        return lstat(dir + "/on", &st) == 0 && (st.st_mode & S_IFMT) == S_IFREG
    }

    /// 이벤트를 앱에 넘기기 전에: 이번에 닿은 손가락(두 개까지)과 UIKit이 고른 뷰.
    fileprivate static func touchesBegan(_ event: UIEvent) -> [Touch] {
        guard touchDir != nil, event.type == .touches, let all = event.allTouches else { return [] }
        let downs = all.filter { $0.phase == .began }
        guard !downs.isEmpty, touchesOn() else { return [] }
        let at = Date().timeIntervalSince1970 * 1000
        return downs.prefix(2).compactMap { t in
            guard let window = t.window else { return nil }
            return Touch(view: t.view, window: window, point: t.location(in: window), at: at)
        }
    }

    /// 넘긴 뒤: 닿은 요소를 적는다. 좌표는 기기 세로 화면 대비 0~1, 테두리는 같은 공간의 점.
    fileprivate static func report(_ touches: [Touch]) {
        guard let dir = touchDir else { return }
        for t in touches {
            touchSeq += 1
            var out: [String: Any] = ["seq": touchSeq, "at": t.at, "pid": Int(getpid())]
            let space = t.window.screen.fixedCoordinateSpace
            let size = space.bounds.size
            guard size.width > 0, size.height > 0 else { continue }
            let p = t.window.convert(t.point, to: space)
            out["x"] = p.x / size.width
            out["y"] = p.y / size.height
            if let e = element(from: t.view ?? t.window.hitTest(t.point, with: nil)) {
                let f = e.convert(e.bounds, to: space)
                out["frame"] = [f.origin.x, f.origin.y, f.size.width, f.size.height]
                out["cls"] = NSStringFromClass(type(of: e))
                let input = e is UITextField || e is UITextView
                if input { out["input"] = true }
                if let id = e.accessibilityIdentifier, !id.isEmpty {
                    out["id"] = id
                    out["same"] = sameID(id, in: e.window ?? t.window)
                }
                // 접근성이 꺼진 앱(XCUITest 없이 켬)은 단추 라벨이 비어 있어 제목으로
                if !input, let label = e.accessibilityLabel ?? (e as? UIButton)?.currentTitle, !label.isEmpty {
                    out["label"] = String(label.prefix(200))
                }
            }
            guard let json = try? JSONSerialization.data(withJSONObject: out) else { continue }
            let path = "\(dir)/touch-\(getpid())-\(touchSeq).json"
            DispatchQueue.global(qos: .utility).async {
                guard touchesOn() else { return }   // 그 사이 끈 기록이면 남기지 않아요
                let tmp = path + ".tmp"
                let fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC | O_NOFOLLOW, 0o600)
                guard fd >= 0 else { return }
                let whole = json.withUnsafeBytes { Darwin.write(fd, $0.baseAddress, json.count) } == json.count
                close(fd)
                if whole { rename(tmp, path) } else { unlink(tmp) }
            }
        }
    }

    /// 닿은 뷰에서 위로: ID가 있거나, 접근성 요소 · 컨트롤 · 셀인 첫 뷰 (12단계까지, 창에서 멈춤).
    /// 셀 안 글자는 터치를 받지 않아(userInteractionEnabled 꺼짐) 셀이나 그 안 단추가 닿은 뷰예요.
    /// 접근성이 꺼진 앱(XCUITest 없이 켬)에서는 단추도 접근성 요소가 아니라서 컨트롤 · 셀로도 멈춰요.
    private static func element(from view: UIView?) -> UIView? {
        var v = view
        for _ in 0..<12 {
            guard let cur = v, !(cur is UIWindow) else { return nil }
            if let id = cur.accessibilityIdentifier, !id.isEmpty { return cur }
            if cur.isAccessibilityElement || cur is UIControl
                || cur is UITableViewCell || cur is UICollectionViewCell { return cur }
            v = cur.superview
        }
        return nil
    }

    /// 창 안에서 같은 ID를 가진 보이는 뷰 수 (5000개까지). 차례는 적지 않아요: 뷰 순서가 화면 순서가 아니에요(목록 셀).
    private static func sameID(_ id: String, in window: UIWindow) -> Int {
        var count = 0, budget = 5000
        func walk(_ v: UIView) {
            budget -= 1
            if budget < 0 || v.isHidden || v.alpha < 0.01 { return }
            if v.accessibilityIdentifier == id { count += 1 }
            v.subviews.forEach(walk)
        }
        walk(window)
        return count
    }

    // MARK: - Entry points

    /// 탭바 버튼: 각 탭의 첫 화면 VC 타입으로 ID를 붙인다 → Tab.<VC타입>
    /// (탭바 버튼은 UIKit이 만들어 프로퍼티 이름이 없다. 아직 열지 않은 탭도 타입은 알 수 있다)
    static func handleTabBar(_ tabBarController: UITabBarController) {
        for child in tabBarController.viewControllers ?? [] {
            let root = (child as? UINavigationController)?.viewControllers.first ?? child
            guard isAppClass(type(of: root)) else { continue }
            let item = child.tabBarItem
            if let current = item?.accessibilityIdentifier, !current.isEmpty { continue }
            let id = "Tab.\(typeName(type(of: root)))"
            item?.accessibilityIdentifier = id
            log("\(id)  <UITabBarItem>")
        }
    }

    static func handle(viewController vc: UIViewController) {
        if let tab = vc as? UITabBarController { handleTabBar(tab) }
        if let tab = vc.tabBarController { handleTabBar(tab) }
        let vcType: AnyClass = type(of: vc)
        guard isAppClass(vcType) else { return }
        let vcName = typeName(vcType)

        // VC가 직접 가진 뷰는 "루트"로 표시한다. 다른 뷰를 훑다가 같은 객체를 만나도 건너뛴다.
        // → 같은 뷰를 VC와 하위 뷰가 함께 들고 있어도 이름이 선언 순서와 무관하게 VC 기준으로 정해진다.
        forEachViewProperty(of: vc) { _, view in
            objc_setAssociatedObject(view, &vcRootKey, true, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        }
        handleBarItems(of: vc, vcName: vcName)
        // UICollectionViewController / UITableViewController의 목록은 UIKit 부모 클래스 프로퍼티라 Mirror에 안 보인다
        if let cvc = vc as? UICollectionViewController, cvc.isViewLoaded {
            assign(cvc.collectionView, id: "\(vcName).collectionView", strong: true)
        }
        if let tvc = vc as? UITableViewController, tvc.isViewLoaded {
            assign(tvc.tableView, id: "\(vcName).tableView", strong: true)
        }
        forEachViewProperty(of: vc) { name, view in
            assign(view, id: "\(vcName).\(name)", strong: true)
            if isAppClass(type(of: view)) {
                walk(view, prefix: typeName(type(of: view)), strong: true)
            }
        }
    }

    private static var lastLayoutWalkKey: UInt8 = 0
    private static var pendingKey: UInt8 = 0

    /// 화면이 뜬 뒤 나중에 만들어진 뷰(옵셔널 프로퍼티에 나중에 대입 등)를 잡기 위해 레이아웃 때 다시 훑는다.
    /// 레이아웃은 자주 일어나므로 VC마다 0.3초에 한 번으로 제한한다.
    static func handleLayout(viewController vc: UIViewController) {
        guard isAppClass(type(of: vc)), vc.viewIfLoaded?.window != nil else { return }
        if objc_getAssociatedObject(vc, &pendingKey) != nil { return }
        let last = (objc_getAssociatedObject(vc, &lastLayoutWalkKey) as? Date) ?? .distantPast
        let delay = max(0, 0.3 - Date().timeIntervalSince(last))
        objc_setAssociatedObject(vc, &pendingKey, true, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak vc] in
            guard let vc else { return }
            objc_setAssociatedObject(vc, &pendingKey, nil, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            objc_setAssociatedObject(vc, &lastLayoutWalkKey, Date(), .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            handle(viewController: vc)
        }
    }

    static func handle(view: UIView) {
        // UIKit 기본 셀(리스트 셀 등)은 앱 클래스가 아니다 → 담고 있는 목록의 ID로 이름을 붙인다
        if !isAppClass(type(of: view)), view is UITableViewCell || view is UICollectionViewCell {
            assignSystemCell(view)
            return
        }
        guard isAppClass(type(of: view)) else { return }
        // 소유자가 있는 뷰는 상위에서 경로 기반으로 훑는다. 여기서는 일단 타입 이름(weak)으로 훑어 두고,
        // 소유자가 나중에 확인되면 strong 이름으로 덮어쓴다. (셀처럼 소유자가 없는 뷰는 weak로 남는다)
        walk(view, prefix: typeName(type(of: view)), strong: false)

        // 셀은 프로퍼티가 아니라 이름을 얻을 수 없다. 셀 타입 이름을 ID로 붙인다 (같은 타입 셀은 index나 라벨로 구분).
        if view is UITableViewCell || view is UICollectionViewCell {
            assign(view, id: typeName(type(of: view)), strong: false)
        }
    }

    /// 시스템 셀: <목록 ID>.cell (같은 목록 안 셀은 index·라벨로 구분)
    private static func assignSystemCell(_ cell: UIView) {
        var node = cell.superview
        while let current = node, !(current is UITableView || current is UICollectionView) {
            node = current.superview
        }
        guard let list = node, let listID = list.accessibilityIdentifier, !listID.isEmpty else { return }
        assign(cell, id: "\(listID).\(systemCellRole(cell, in: list))", strong: false)
    }

    /// 셀로 쓰였는지, 섹션 헤더/푸터(supplementary)로 쓰였는지
    private static func systemCellRole(_ view: UIView, in list: UIView) -> String {
        if let collection = list as? UICollectionView {
            for kind in [UICollectionView.elementKindSectionHeader, UICollectionView.elementKindSectionFooter] {
                if collection.visibleSupplementaryViews(ofKind: kind).contains(where: { $0 === view }) {
                    return kind == UICollectionView.elementKindSectionHeader ? "header" : "footer"
                }
            }
        }
        if let table = list as? UITableView, let cell = view as? UITableViewCell, table.indexPath(for: cell) == nil {
            return "header"
        }
        return "cell"
    }

    /// 목록이 ID를 받은 뒤, 이미 화면에 있는 시스템 셀·헤더에도 이름을 붙인다
    private static func assignVisibleSystemCells(of list: UIView) {
        var cells: [UIView]
        if let table = list as? UITableView { cells = table.visibleCells }
        else if let collection = list as? UICollectionView {
            cells = collection.visibleCells
            for kind in [UICollectionView.elementKindSectionHeader, UICollectionView.elementKindSectionFooter] {
                cells += collection.visibleSupplementaryViews(ofKind: kind)
            }
        }
        else { return }
        for cell in cells where !isAppClass(type(of: cell)) && (cell is UITableViewCell || cell is UICollectionViewCell) {
            assignSystemCell(cell)
        }
    }

    /// 내비게이션 바·툴바 버튼 (UIBarButtonItem은 UIView가 아니라 따로 처리)
    /// - VC 프로퍼티면 <VC>.<프로퍼티>, 아니면 위치 <VC>.nav.left.0 / nav.right.0 / toolbar.0
    private static func handleBarItems(of vc: UIViewController, vcName: String) {
        var named = Set<ObjectIdentifier>()
        var mirror: Mirror? = Mirror(reflecting: vc)
        while let current = mirror {
            if let subject = current.subjectType as? AnyClass, !isAppClass(subject) { break }
            for child in current.children {
                guard let label = child.label, let item = unwrap(child.value) as? UIBarItem else { continue }
                named.insert(ObjectIdentifier(item))
                setBarItem(item, id: "\(vcName).\(cleanName(label))")
            }
            mirror = current.superclassMirror
        }
        let groups: [(String, [UIBarButtonItem]?)] = [
            ("nav.left", vc.navigationItem.leftBarButtonItems),
            ("nav.right", vc.navigationItem.rightBarButtonItems),
            ("toolbar", vc.toolbarItems),
        ]
        for (place, items) in groups {
            for (index, item) in (items ?? []).enumerated() where !named.contains(ObjectIdentifier(item)) {
                setBarItem(item, id: "\(vcName).\(place).\(index)")
            }
        }
    }

    private static func setBarItem(_ item: UIBarItem, id: String) {
        if let current = item.accessibilityIdentifier, !current.isEmpty { return }
        item.accessibilityIdentifier = id
        log("\(id)  <\(typeName(type(of: item)))>")
    }

    // MARK: - Walking

    private static var visiting = Set<ObjectIdentifier>()
    private static var depth = 0

    private static func walk(_ view: UIView, prefix: String, strong: Bool) {
        if let previous = objc_getAssociatedObject(view, &walkedKey) as? String {
            let previousStrong = (objc_getAssociatedObject(view, &walkedStrongKey) as? Bool) ?? false
            if previousStrong && !strong { return }               // strong을 weak로 바꾸지 않음
            // 이미 같은 이름으로 훑었어도 다시 훑는다(나중에 추가된 프로퍼티 반영). assign이 중복 대입을 막는다.
            // 단 무한 재귀를 막기 위해 같은 walk 패스 안에서는 한 번만.
            if previous == prefix && previousStrong == strong && visiting.contains(ObjectIdentifier(view)) { return }
        }
        visiting.insert(ObjectIdentifier(view))
        defer { if depth == 0 { visiting.removeAll() } }
        depth += 1
        defer { depth -= 1 }
        objc_setAssociatedObject(view, &walkedKey, prefix, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        objc_setAssociatedObject(view, &walkedStrongKey, strong, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)

        forEachViewProperty(of: view) { name, child in
            guard child !== view else { return }
            if strong, objc_getAssociatedObject(child, &vcRootKey) != nil { return } // VC 루트는 VC가 이름 지음
            let id = "\(prefix).\(name)"
            assign(child, id: id, strong: strong)
            if isAppClass(type(of: child)) {
                walk(child, prefix: id, strong: strong)
            }
        }
    }

    private static func assign(_ view: UIView, id: String, strong: Bool) {
        let ours = objc_getAssociatedObject(view, &autoIDKey) as? String
        if let current = view.accessibilityIdentifier, !current.isEmpty, current != ours,
           !isImageAssetName(current, of: view) {
            return // 앱이 직접 붙인 ID
        }
        var shouldSet = true
        if ours != nil {
            let oursStrong = (objc_getAssociatedObject(view, &strongKey) as? Bool) ?? false
            if oursStrong && !strong { shouldSet = false }
            if ours == id && oursStrong == strong { shouldSet = false }
        }
        if shouldSet {
            view.accessibilityIdentifier = id
            objc_setAssociatedObject(view, &autoIDKey, id, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            objc_setAssociatedObject(view, &strongKey, strong, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            log("\(id)  <\(typeName(type(of: view)))>\(strong ? "" : " (weak)")")
        }
        guard let finalID = view.accessibilityIdentifier, finalID == (objc_getAssociatedObject(view, &autoIDKey) as? String) else { return }

        // UIKit 복합 컨트롤의 안쪽 요소 (ID가 그대로여도 매번: 셀은 스크롤로 새로 생긴다)
        if let searchBar = view as? UISearchBar {
            assign(searchBar.searchTextField, id: "\(finalID).textField", strong: strong)
        }
        if view is UITableView || view is UICollectionView {
            assignVisibleSystemCells(of: view)
        }
    }

    /// UIImageView는 ID가 없으면 이미지 에셋 이름을 ID처럼 돌려준다. 이건 앱이 붙인 ID가 아니다.
    private static func isImageAssetName(_ id: String, of view: UIView) -> Bool {
        guard let imageView = view as? UIImageView else { return false }
        return imageView.image?.accessibilityIdentifier == id
    }

    // MARK: - Reflection

    /// 객체와 앱 소속 부모 클래스의 저장 프로퍼티 중 UIView(또는 UIView 배열)를 넘겨준다.
    private static func forEachViewProperty(of object: AnyObject, _ body: (String, UIView) -> Void) {
        var mirror: Mirror? = Mirror(reflecting: object)
        while let current = mirror {
            if let subject = current.subjectType as? AnyClass, !isAppClass(subject) { break }
            for child in current.children {
                guard let rawLabel = child.label else { continue }
                let name = cleanName(rawLabel)
                guard let value = unwrap(child.value) else { continue }

                if let view = value as? UIView {
                    body(name, view)
                } else if let views = value as? [UIView] {
                    for (index, view) in views.enumerated() { body("\(name).\(index)", view) }
                }
            }
            mirror = current.superclassMirror
        }
    }

    private static func unwrap(_ value: Any) -> Any? {
        let mirror = Mirror(reflecting: value)
        guard mirror.displayStyle == .optional else { return value }
        return mirror.children.first.map { unwrap($0.value) } ?? nil
    }

    private static func cleanName(_ label: String) -> String {
        // lazy var 내부 이름: $__lazy_storage_$_foo
        if label.hasPrefix("$__lazy_storage_$_") {
            return String(label.dropFirst("$__lazy_storage_$_".count))
        }
        // property wrapper 내부 이름: _foo
        if label.hasPrefix("_") { return String(label.dropFirst()) }
        return label
    }

    private static func isAppClass(_ cls: AnyClass) -> Bool {
        Bundle(for: cls) == Bundle.main
    }

    private static func typeName(_ cls: AnyClass) -> String {
        // 모듈 이름과 제네릭 인자 제거: app.LoginView -> LoginView
        let full = String(describing: cls)
        return full.split(separator: "<").first.map(String.init) ?? full
    }

    // MARK: - Utils

    private static func swizzle(_ cls: AnyClass, _ original: Selector, _ replacement: Selector) {
        guard let o = class_getInstanceMethod(cls, original),
              let r = class_getInstanceMethod(cls, replacement) else {
            log("swizzle failed: \(original)")
            return
        }
        method_exchangeImplementations(o, r)
    }

    private static func log(_ message: String) {
        guard logEnabled else { return }
        NSLog("[QAAutoID] %@", message)
    }
}

// MARK: - Swizzled methods

extension UIViewController {
    @objc func qa_viewDidAppear(_ animated: Bool) {
        qa_viewDidAppear(animated) // 원래 구현 호출
        QAAutoID.handle(viewController: self)
    }
}

extension UIViewController {
    @objc func qa_viewDidLayoutSubviews() {
        qa_viewDidLayoutSubviews() // 원래 구현 호출
        QAAutoID.handleLayout(viewController: self)
    }
}

extension UIApplication {
    @objc func qa_sendEvent(_ event: UIEvent) {
        let began = QAAutoID.touchesBegan(event)
        qa_sendEvent(event) // 원래 구현 호출
        if !began.isEmpty { DispatchQueue.main.async { QAAutoID.report(began) } }
    }
}

extension UIView {
    @objc func qa_didMoveToWindow() {
        qa_didMoveToWindow() // 원래 구현 호출
        if window != nil { QAAutoID.handle(view: self) }
    }
}
