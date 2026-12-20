//
//  QASynth.swift
//  좌표 터치를 XCTest 이벤트 합성으로 넣는다 (상주 실행기 /touch — AI 직접 터치·라이브 세션·qakit touch).
//
//  비공개 API (Xcode 27에서 확인): XCSynthesizedEventRecord · XCPointerEventPath · XCTRunnerDaemonSession.daemonProxy
//  ._XCT_synthesizeEvent:completion:  — 오픈소스 Maestro의 iOS 드라이버와 같은 방식.
//  시뮬레이터 HID 주입(simtouch)은 부팅에 따라 시뮬레이터 안 경로가 막혀 조용히 무시될 때가 있지만(docs/private-apis.md),
//  이 길은 XCUITest 탭과 같은 테스트 데몬을 거쳐 늘 먹힌다. XCUICoordinate.tap()과 달리 앱이 한가해질 때까지 기다리지 않는다.
//

import UIKit
import XCTest

public enum QASynth {
    public struct Failure: Error, CustomStringConvertible {
        public let description: String
    }

    /// body: {"action": "tap" | "press" | "swipe", "x", "y" (화면 대비 0~1), "x2", "y2" (swipe), "ms" (tap 누름) | "seconds" (press·swipe)}
    /// → {"screen": [폭, 높이], "points": [[x, y], …]} (포인트)
    public static func perform(_ body: [String: Any]) throws -> [String: Any] {
        let action = body["action"] as? String ?? "tap"
        func number(_ key: String) throws -> Double {
            guard let v = (body[key] as? NSNumber)?.doubleValue else { throw Failure(description: "\(key) 없음 (화면 대비 0~1)") }
            return v
        }
        let size = screenSize()
        func point(_ x: Double, _ y: Double) -> CGPoint {
            CGPoint(x: min(max(x, 0), 1) * Double(size.width), y: min(max(y, 0), 1) * Double(size.height))
        }
        let start = point(try number("x"), try number("y"))
        var points = [start]
        let record = try makeRecord(name: "qakit \(action)")
        let path = try makePath(at: start)
        let total: Double
        switch action {
        case "tap", "press":
            let hold = action == "tap"
                ? max((body["ms"] as? NSNumber)?.doubleValue ?? 60, 30) / 1000
                : max((body["seconds"] as? NSNumber)?.doubleValue ?? 1, 0.1)
            try liftUp(path, at: hold)
            total = hold
        case "swipe":
            let end = point(try number("x2"), try number("y2"))
            let secs = max((body["seconds"] as? NSNumber)?.doubleValue ?? 0.4, 0.05)
            try move(path, to: end, at: secs)
            try liftUp(path, at: secs + 0.02)
            points.append(end)
            total = secs + 0.02
        default:
            throw Failure(description: "모르는 action: \(action) (tap · press · swipe)")
        }
        try add(path, to: record)
        try synthesize(record, timeout: total + 10)
        return ["screen": [Double(size.width), Double(size.height)], "points": points.map { [Double($0.x), Double($0.y)] }]
    }

    /// 기기 화면 크기(포인트). 실행기 앱(XCTRunner) 자신의 UIScreen은 실행 화면이 없어 320×480 호환 모드라
    /// (iPhone 17 Pro iOS 26.5에서 0.862, 0.308을 누르면 이메일 칸이 눌렸다) SpringBoard 크기로 잰다. 처음 한 번만 잰다.
    private static var measured: CGSize?
    static func screenSize() -> CGSize {
        if let measured { return measured }
        var size = XCUIApplication(bundleIdentifier: "com.apple.springboard").frame.size
        if size.width < 1 || size.height < 1 {
            size = UIScreen.main.bounds.size   // 못 재면 예전처럼 (세로 기준, 기기 회전은 아직 다루지 않음)
        } else {
            measured = size
        }
        return size
    }

    /// 화면 좌표(포인트) 한 점을 바로 누른다 — 시나리오 tap 단계 (요소 frame이 이미 포인트라 화면 크기 변환이 없다).
    /// 실행기 앱 자신의 UIScreen 크기는 기기와 다를 수 있다(실행 화면이 없으면 320×480 호환 모드).
    public static func tap(at point: CGPoint, ms: Double = 60) throws {
        let record = try makeRecord(name: "qakit tap")
        let path = try makePath(at: point)
        try liftUp(path, at: ms / 1000)
        try add(path, to: record)
        try synthesize(record, timeout: 10, gesture: ms / 1000)
    }

    /// 화면 좌표(포인트) 한 점을 `seconds` 동안 누르고 있다가 뗀다 — 시나리오 long-press 단계.
    /// XCUIElement.press(forDuration:)과 달리 앞뒤로 앱이 한가해질 때까지 기다리지 않는다.
    public static func press(at point: CGPoint, seconds: Double) throws {
        let hold = max(seconds, 0.1)
        let record = try makeRecord(name: "qakit press")
        let path = try makePath(at: point)
        try liftUp(path, at: hold)
        try add(path, to: record)
        try synthesize(record, timeout: hold + 10, gesture: hold)
    }

    /// 화면 좌표(포인트) `from`을 누르고 `hold`초 뒤부터 `seconds` 동안 `to`로 옮긴 뒤, `holdEnd`초 있다가 뗀다
    /// — 시나리오 drag · swipe 단계. 쓸기(swipe)는 hold · holdEnd를 0에 가깝게 해 튕기듯 움직인다.
    public static func drag(from: CGPoint, to: CGPoint, seconds: Double, hold: Double = 0, holdEnd: Double = 0) throws {
        let secs = max(seconds, 0.05)
        let record = try makeRecord(name: "qakit drag")
        let path = try makePath(at: from)
        if hold > 0 { try move(path, to: from, at: hold) }
        try move(path, to: to, at: hold + secs)
        if holdEnd > 0 { try move(path, to: to, at: hold + secs + holdEnd) }
        let total = hold + secs + max(holdEnd, 0.02)
        try liftUp(path, at: total)
        try add(path, to: record)
        try synthesize(record, timeout: total + 10, gesture: total)
    }

    /// 입력 중인 칸에 글자를 이벤트 합성으로 친다 — 시나리오 type 단계. XCUIElement.typeText는 치기 전후로 앱이
    /// 한가해질 때까지 기다려 14자에 0.5~0.6초였다. `speed`는 초당 글자 수 (오픈소스 Maestro의 iOS 드라이버와 같은 길).
    /// 비공개 메서드가 없으면(Xcode가 바뀜) 던지므로 부르는 쪽이 typeText로 돌아간다.
    public static func type(_ text: String, speed: Int = 60) throws {
        guard !text.isEmpty else { return }
        let record = try makeRecord(name: "qakit type")
        let allocated = allocate(try objcClass("XCPointerEventPath"))
        let (initSel, initImp) = try method(allocated, "initForTextInput")
        typealias Init = @convention(c) (NSObject, Selector) -> Unmanaged<NSObject>?
        guard let path = unsafeBitCast(initImp, to: Init.self)(allocated, initSel)?.takeRetainedValue() else {
            throw Failure(description: "글자 입력용 XCPointerEventPath를 만들지 못함")
        }
        let (sel, imp) = try method(path, "typeText:atOffset:typingSpeed:shouldRedact:")
        typealias TypeText = @convention(c) (NSObject, Selector, NSString, Double, UInt64, Bool) -> Void
        unsafeBitCast(imp, to: TypeText.self)(path, sel, text as NSString, 0, UInt64(max(speed, 1)), false)
        try add(path, to: record)
        let secs = Double(text.count) / Double(max(speed, 1))
        try synthesize(record, timeout: secs + 10, gesture: secs)
    }

    // MARK: 비공개 클래스 (이름으로 찾고 정확한 C 형식으로 부른다 — 형식이 틀리면 죽으므로 Xcode가 바뀌면 docs/reverse-engineering.md로 다시 확인)

    private static func objcClass(_ name: String) throws -> AnyClass {
        guard let cls = NSClassFromString(name) else { throw Failure(description: "\(name)이 없음 (Xcode가 바뀌었을 수 있음)") }
        return cls
    }

    private static func method(_ target: AnyObject, _ name: String) throws -> (Selector, IMP) {
        let sel = NSSelectorFromString(name)
        guard let obj = target as? NSObject, obj.responds(to: sel), let imp = obj.method(for: sel) else {
            throw Failure(description: "\(name)이 없음 (Xcode가 바뀌었을 수 있음)")
        }
        return (sel, imp)
    }

    /// alloc → init… : alloc 결과는 init이 가져가므로(+1을 넘김) 소유하지 않고, init 결과를 소유한다
    private static func allocate(_ cls: AnyClass) -> NSObject {
        typealias Alloc = @convention(c) (AnyClass, Selector) -> Unmanaged<NSObject>
        let sel = NSSelectorFromString("alloc")
        return unsafeBitCast(class_getMethodImplementation(object_getClass(cls), sel), to: Alloc.self)(cls, sel).takeUnretainedValue()
    }

    private static func makeRecord(name: String) throws -> NSObject {
        let allocated = allocate(try objcClass("XCSynthesizedEventRecord"))
        let (sel, imp) = try method(allocated, "initWithName:interfaceOrientation:")
        typealias Init = @convention(c) (NSObject, Selector, NSString, Int) -> Unmanaged<NSObject>?
        guard let record = unsafeBitCast(imp, to: Init.self)(allocated, sel, name as NSString, 1)?.takeRetainedValue() else {   // 1 = 세로
            throw Failure(description: "XCSynthesizedEventRecord를 만들지 못함")
        }
        return record
    }

    private static func makePath(at point: CGPoint) throws -> NSObject {
        let allocated = allocate(try objcClass("XCPointerEventPath"))
        let (sel, imp) = try method(allocated, "initForTouchAtPoint:offset:")
        typealias Init = @convention(c) (NSObject, Selector, CGPoint, Double) -> Unmanaged<NSObject>?
        guard let path = unsafeBitCast(imp, to: Init.self)(allocated, sel, point, 0)?.takeRetainedValue() else {
            throw Failure(description: "XCPointerEventPath를 만들지 못함")
        }
        return path
    }

    private static func move(_ path: NSObject, to point: CGPoint, at offset: Double) throws {
        let (sel, imp) = try method(path, "moveToPoint:atOffset:")
        typealias Move = @convention(c) (NSObject, Selector, CGPoint, Double) -> Void
        unsafeBitCast(imp, to: Move.self)(path, sel, point, offset)
    }

    private static func liftUp(_ path: NSObject, at offset: Double) throws {
        let (sel, imp) = try method(path, "liftUpAtOffset:")
        typealias Lift = @convention(c) (NSObject, Selector, Double) -> Void
        unsafeBitCast(imp, to: Lift.self)(path, sel, offset)
    }

    private static func add(_ path: NSObject, to record: NSObject) throws {
        let (sel, imp) = try method(record, "addPointerEventPath:")
        typealias Add = @convention(c) (NSObject, Selector, NSObject) -> Void
        unsafeBitCast(imp, to: Add.self)(record, sel, path)
    }

    /// 앞서 보낸 합성의 완료 콜백 (`gesture`로 일찍 돌아온 것). 다음 합성 전에 끝났는지 · 실패했는지 본다.
    private static var pendingDone = true
    private static var pendingFailure: NSError?

    /// 테스트 데몬에 보내고 끝날 때까지 기다린다. 완료 콜백이 메인 큐로 올 수 있어 세마포어 대신 런루프를 돌리며 기다린다.
    ///
    /// `gesture`(손짓 길이, 초)를 주면 완료 콜백을 끝까지 기다리지 않는다: 손짓이 기기에 닿는 건 보내고 약 0.07초
    /// 뒤인데, 완료 콜백은 손짓이 끝나고도 약 0.22초 뒤에 와서 탭 · 끌기 · 길게 누르기마다 그만큼 늦었다
    /// (2026-12-19 측정). 그래서 손짓 길이 + 0.12초까지만 기다리고 돌아가며, 콜백은 다음 합성 전에 마저 기다려
    /// 실패를 놓치지 않는다 (그 사이 waitAppIdle이 보통 0.1초 넘게 걸려 대개 이미 와 있다).
    private static func synthesize(_ record: NSObject, timeout: Double, gesture: Double? = nil) throws {
        // 앞 합성이 아직이면 마저 기다리고, 실패했으면 알린다
        let before = Date().addingTimeInterval(2)
        while !pendingDone && Date() < before {
            RunLoop.current.run(until: Date().addingTimeInterval(0.005))
        }
        if let failure = pendingFailure {
            pendingFailure = nil
            throw Failure(description: "앞 이벤트 합성 실패: \(failure.localizedDescription)")
        }
        let sessionClass = try objcClass("XCTRunnerDaemonSession")
        typealias Shared = @convention(c) (AnyClass, Selector) -> Unmanaged<NSObject>?
        let sharedSel = NSSelectorFromString("sharedSession")
        guard let session = unsafeBitCast(class_getMethodImplementation(object_getClass(sessionClass), sharedSel), to: Shared.self)(sessionClass, sharedSel)?
                .takeUnretainedValue(),
              let proxy = session.perform(NSSelectorFromString("daemonProxy"))?.takeUnretainedValue() as? NSObject else {
            throw Failure(description: "테스트 데몬 연결(XCTRunnerDaemonSession.daemonProxy)이 없음")
        }
        let sel = NSSelectorFromString("_XCT_synthesizeEvent:completion:")
        guard let imp = proxy.method(for: sel) else { throw Failure(description: "_XCT_synthesizeEvent:completion:이 없음") }
        typealias Synthesize = @convention(c) (NSObject, Selector, NSObject, @escaping @convention(block) (NSError?) -> Void) -> Void
        var done = false
        var failure: NSError?
        pendingDone = false
        unsafeBitCast(imp, to: Synthesize.self)(proxy, sel, record) { error in
            failure = error
            done = true
            pendingFailure = error
            pendingDone = true
        }
        let early = gesture.map { Date().addingTimeInterval($0 + 0.12) }
        let deadline = Date().addingTimeInterval(timeout)
        while !done && Date() < deadline {
            if let early, Date() >= early { return }   // 손짓은 이미 닿았어요. 콜백은 다음 합성 전에.
            RunLoop.current.run(until: Date().addingTimeInterval(0.005))
        }
        pendingFailure = nil
        if !done { throw Failure(description: "이벤트 합성이 \(Int(timeout))초 안에 끝나지 않음") }
        if let failure { throw Failure(description: "이벤트 합성 실패: \(failure.localizedDescription)") }
    }
}
