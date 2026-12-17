#!/usr/bin/env xcrun swift
// macho-tools — 비공개 바이너리 조사 도우미 (docs/reverse-engineering.md). 예전 macho-tools.py를 옮겼어요 (Q8).
//
// 읽기만 해요. 필요한 것: Xcode 명령줄 도구(otool · nm · lldb · swift-demangle).

import Foundation

let usage = """
macho-tools — 비공개 바이너리 조사 도우미 (docs/reverse-engineering.md).

  xcrun swift scripts/macho-tools.swift fields <바이너리>              Swift 필드 이름(__swift5_reflstr) — 구조체 속성·CodingKeys 후보
  xcrun swift scripts/macho-tools.swift symbols <바이너리> <정규식>     심볼을 풀어서(swift-demangle) 주소와 함께
  xcrun swift scripts/macho-tools.swift disasm <바이너리> <주소|정규식> [줄 수]
                                                                     한 함수를 역어셈블 (Swift 심볼은 otool 라벨에 안 나와 주소로)
  xcrun swift scripts/macho-tools.swift calls <바이너리> <주소|정규식>  그 함수가 부르는 것만 (bl·b·blraa — 무엇을 부르는지 빠르게)

읽기만 한다. 필요한 것: Xcode 명령줄 도구(otool·nm·lldb·swift-demangle).
"""

func die(_ message: String) -> Never {
    FileHandle.standardError.write((message + "\n").data(using: .utf8)!)
    exit(1)
}

/// 명령을 돌려 표준 출력을 받아요 (표준 오류는 버려요). `input`이 있으면 표준 입력으로 넣어요.
func run(_ args: [String], input: String? = nil) -> String {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/env")
    process.arguments = args
    let out = Pipe()
    process.standardOutput = out
    process.standardError = FileHandle.nullDevice
    let inPipe = input.map { _ in Pipe() }
    if let inPipe { process.standardInput = inPipe }
    do { try process.run() } catch { return "" }
    if let input, let inPipe {
        // 출력을 읽는 동안 막히지 않게 입력은 따로 써요.
        DispatchQueue.global().async {
            inPipe.fileHandleForWriting.write(input.data(using: .utf8)!)
            try? inPipe.fileHandleForWriting.close()
        }
    }
    let data = out.fileHandleForReading.readDataToEndOfFile()
    process.waitUntilExit()
    return String(decoding: data, as: UTF8.self)
}

func regex(_ pattern: String) -> NSRegularExpression {
    do { return try NSRegularExpression(pattern: pattern) } catch { die("정규식이 이상함: \(pattern)") }
}

func search(_ re: NSRegularExpression, _ text: String) -> NSTextCheckingResult? {
    re.firstMatch(in: text, range: NSRange(text.startIndex..., in: text))
}

func group(_ m: NSTextCheckingResult, _ i: Int, _ text: String) -> String {
    Range(m.range(at: i), in: text).map { String(text[$0]) } ?? ""
}

func lines(_ text: String) -> [String] {
    text.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline).map(String.init)
        .dropLastIfEmpty()
}

extension Array where Element == String {
    func dropLastIfEmpty() -> [String] { last == "" ? Array(dropLast()) : self }
}

func archs(_ path: String) -> String {
    let out = run(["lipo", "-archs", path]).split(whereSeparator: \.isWhitespace).map(String.init)
    return out.contains("arm64e") ? "arm64e" : (out.first ?? "arm64")
}

/// 파일 안 구역 바이트 (otool -l로 위치를 찾아 그대로 읽어요 — otool -s는 4바이트씩 뒤집혀 나와요).
func section(_ path: String, _ segname: String, _ sectname: String) -> Data {
    let out = run(["otool", "-arch", archs(path), "-l", path])
    let pattern = "sectname " + NSRegularExpression.escapedPattern(for: sectname)
        + "\\n\\s+segname " + NSRegularExpression.escapedPattern(for: segname)
        + "\\n\\s+addr 0x[0-9a-f]+\\n\\s+size (0x[0-9a-f]+)\\n\\s+offset (\\d+)"
    guard let m = search(regex(pattern), out),
          let size = Int(group(m, 1, out).dropFirst(2), radix: 16),
          let offset = UInt64(group(m, 2, out)),
          let file = FileHandle(forReadingAtPath: path)
    else { return Data() }
    // 유니버설 바이너리면 오프셋이 그 아키텍처 조각 기준이라 lipo -thin 없이 맞지 않을 수 있어요 → 단일 아키텍처 파일에 써요
    defer { try? file.close() }
    try? file.seek(toOffset: offset)
    return (try? file.read(upToCount: size)) ?? Data()
}

func demangle(_ names: [String]) -> [String] {
    lines(run(["xcrun", "swift-demangle", "--simplified"], input: names.joined(separator: "\n")))
}

struct Symbol { let addr: String; let kind: String; let raw: String; let name: String }

func symbols(_ path: String, _ pattern: String) -> [Symbol] {
    var rows: [(String, String, String)] = []
    for line in lines(run(["nm", "-arch", archs(path), path])) {
        let parts = line.split(whereSeparator: \.isWhitespace).map(String.init)
        if parts.count >= 3 && "TtSsDd".contains(parts[1]) {
            rows.append((parts[0], parts[1], parts[2]))
        }
    }
    let plain = demangle(rows.map { $0.2 })
    let re = regex(pattern)
    return zip(rows, plain)
        .filter { search(re, $0.1) != nil || search(re, $0.0.2) != nil }
        .map { Symbol(addr: $0.0.0, kind: $0.0.1, raw: $0.0.2, name: $0.1) }
}

func stripZeros(_ s: String) -> String { String(s.drop(while: { $0 == "0" })) }

func resolve(_ path: String, _ target: String) -> Int {
    if let m = search(regex("^(0x)?[0-9a-fA-F]+$"), target), m.range.length == (target as NSString).length {
        let hex = target.hasPrefix("0x") ? String(target.dropFirst(2)) : target
        if let value = Int(hex, radix: 16) { return value }
    }
    let hits = symbols(path, target).filter { $0.kind == "T" || $0.kind == "t" }
    guard let first = hits.first else { die("함수를 찾지 못함: \(target)") }
    if hits.count > 1 {
        var text = "여러 개가 맞음 — 첫 번째를 씀:\n"
        for hit in hits.prefix(8) { text += "  0x\(stripZeros(hit.addr))  \(hit.name)\n" }
        FileHandle.standardError.write(text.data(using: .utf8)!)
    }
    return Int(first.addr, radix: 16) ?? 0
}

func disasm(_ path: String, _ addr: Int, _ count: Int = 400) -> [String] {
    let out = run([
        "lldb", "--batch", "-o", "target create --arch \(archs(path)) \(path)",
        "-o", "disassemble -s 0x\(String(addr, radix: 16)) -c \(count)",
    ])
    let start = regex("\\[0x[0-9a-f]+\\] <\\+")
    var body: [String] = []
    var started = false
    for line in lines(out) {
        let trimmed = line.trimmingCharacters(in: .whitespacesAndNewlines)
        if search(start, line) != nil {
            started = true
        } else if started && trimmed.isEmpty {
            break  // 다음 함수 전에 빈 줄
        }
        if started { body.append(trimmed) }
    }
    return body
}

let argv = CommandLine.arguments
if argv.count < 3 { die(usage) }
let (command, path) = (argv[1], argv[2])
switch command {
case "fields":
    let data = section(path, "__TEXT", "__swift5_reflstr")
    let names = data.split(separator: 0).map { String(decoding: $0, as: UTF8.self) }
    print("\(names.count)개")
    print(names.joined(separator: " "))
case "symbols":
    if argv.count < 4 { die(usage) }
    for s in symbols(path, argv[3]) {
        let addr = stripZeros(s.addr)
        print("0x\(addr.isEmpty ? "0" : addr)  \(s.kind)  \(s.name)")
    }
case "disasm", "calls":
    if argv.count < 4 { die(usage) }
    let addr = resolve(path, argv[3])
    let count = argv.count > 4 ? (Int(argv[4]) ?? 400) : 400
    let call = regex("\\s(bl|b|blr|blraa|blraaz|braa|braaz|br)\\s")
    for line in disasm(path, addr, count) where command == "disasm" || search(call, line) != nil {
        print(line)
    }
default:
    die(usage)
}
