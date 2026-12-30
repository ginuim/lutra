import AppKit
import CoreGraphics
import Foundation

// MARK: - Theme (mirrors crates/lutra-daemon/src/ui_render.rs)

enum Theme {
    static let cardBgTop = NSColor(srgbRed: 36/255, green: 32/255, blue: 34/255, alpha: 0.96)
    static let cardBgBot = NSColor(srgbRed: 24/255, green: 21/255, blue: 23/255, alpha: 0.97)
    static let cardBorder = NSColor(srgbRed: 255/255, green: 196/255, blue: 148/255, alpha: 0.24)
    static let divider = NSColor(srgbRed: 255/255, green: 196/255, blue: 148/255, alpha: 0.12)

    static let accentTop = NSColor(srgbRed: 255/255, green: 148/255, blue: 68/255, alpha: 1.0)
    static let accentBot = NSColor(srgbRed: 235/255, green: 108/255, blue: 34/255, alpha: 1.0)
    static let accentHoverTop = NSColor(srgbRed: 255/255, green: 166/255, blue: 94/255, alpha: 1.0)
    static let accentHoverBot = NSColor(srgbRed: 245/255, green: 124/255, blue: 48/255, alpha: 1.0)
    static let accentBorder = NSColor(srgbRed: 255/255, green: 224/255, blue: 192/255, alpha: 0.34)

    static let hoverPill = NSColor(srgbRed: 255/255, green: 168/255, blue: 102/255, alpha: 0.16)
    static let hoverPillBorder = NSColor(srgbRed: 255/255, green: 196/255, blue: 146/255, alpha: 0.20)
    static let closeHoverBg = NSColor(srgbRed: 255/255, green: 106/255, blue: 106/255, alpha: 0.20)
    static let closeHoverFg = NSColor(srgbRed: 255/255, green: 158/255, blue: 152/255, alpha: 1.0)

    static let modeEnBg = NSColor(srgbRed: 54/255, green: 47/255, blue: 46/255, alpha: 1.0)
    static let modeEnBgHover = NSColor(srgbRed: 68/255, green: 59/255, blue: 57/255, alpha: 1.0)
    static let modeEnBorder = NSColor(srgbRed: 255/255, green: 192/255, blue: 144/255, alpha: 0.18)
    static let modeEnText = NSColor(srgbRed: 224/255, green: 206/255, blue: 194/255, alpha: 1.0)

    static let preeditText = NSColor(srgbRed: 255/255, green: 192/255, blue: 134/255, alpha: 1.0)
    static let brandText = NSColor(srgbRed: 252/255, green: 240/255, blue: 232/255, alpha: 1.0)
    static let idxActive = NSColor(srgbRed: 255/255, green: 232/255, blue: 210/255, alpha: 1.0)
    static let textActive = NSColor.white
    static let idxNormal = NSColor(srgbRed: 164/255, green: 148/255, blue: 138/255, alpha: 1.0)
    static let textNormal = NSColor(srgbRed: 244/255, green: 237/255, blue: 232/255, alpha: 1.0)
    static let iconNormal = NSColor(srgbRed: 186/255, green: 168/255, blue: 156/255, alpha: 1.0)
    static let iconHover = NSColor(srgbRed: 255/255, green: 244/255, blue: 236/255, alpha: 1.0)
    static let iconDisabled = NSColor(srgbRed: 164/255, green: 148/255, blue: 138/255, alpha: 0.30)

    static let editorBg = NSColor(srgbRed: 22/255, green: 20/255, blue: 21/255, alpha: 1.0)
    static let editorSurface = NSColor(srgbRed: 31/255, green: 28/255, blue: 30/255, alpha: 1.0)
    static let editorHint = NSColor(srgbRed: 152/255, green: 138/255, blue: 129/255, alpha: 1.0)
}

// MARK: - Engine State & Stdio Bridge

struct EngineState {
    var handled: Bool = false
    var chineseMode: Bool = true
    var expanded: Bool = false
    var page: Int = 0
    var hasNextPage: Bool = false
    var highlightedIndex: Int = 0
    var totalCandidates: Int = 0
    var preedit: String = ""
    var commit: String = ""
    var candidates: [String] = []
}

struct DictPackConfig {
    var id: String
    var name: String
    var category: String
    var enabled: Bool
    var weight: Double
    var file: String
    var entryCount: Int
    var version: String
    var sha256: String
    var source: String
}

struct AppConfig {
    var baseEntries: Int = 0
    var activeOverlays: Int = 0
    var totalEntries: Int = 0
    var dictsDir: String = ""
    var toggleHotkey: String = "shift"
    var inputScheme: String = "pinyin"
    var dictionaries: [DictPackConfig] = []
}

let kToggleHotkeyOptions: [(id: String, label: String)] = [
    ("shift", "轻按 Shift（左/右均可）"),
    ("lshift", "仅轻按左 Shift"),
    ("rshift", "仅轻按右 Shift"),
    ("ctrl", "轻按 Ctrl（左/右均可）"),
    ("lctrl", "仅轻按左 Ctrl"),
    ("rctrl", "仅轻按右 Ctrl"),
    ("ctrl_space", "Ctrl + Space（组合键）"),
    ("disabled", "禁用快捷键切换"),
]

let kDictCategories: [String] = ["企业词库", "部门词库", "个人词库", "通用词库"]
let kDictWeights: [(label: String, value: Double)] = [
    ("2.5（推荐 · 企业词优先）", 2.5),
    ("4.0（高优 · 强置顶）", 4.0),
    ("1.5（温和加权）", 1.5),
    ("1.0（标准权重）", 1.0),
]

final class LutraBridge {
    private let process = Process()
    private let stdinPipe = Pipe()
    private let stdoutPipe = Pipe()
    private var readBuffer = Data()
    private(set) var otterImage: NSImage?
    private(set) var dictEntryCount: Int = 0

    init(daemonPath: String, dictPath: String?) {
        process.executableURL = URL(fileURLWithPath: daemonPath)
        var args = ["--stdio"]
        if let dictPath = dictPath, FileManager.default.fileExists(atPath: dictPath) {
            args.append(contentsOf: ["--dict", dictPath])
        }
        process.arguments = args
        process.standardInput = stdinPipe
        process.standardOutput = stdoutPipe
        process.standardError = FileHandle.standardError
    }

    func start() -> Bool {
        do {
            try process.run()
        } catch {
            fputs("Failed to launch lutra-daemon --stdio: \(error)\n", stderr)
            return false
        }
        guard let ready = readLine(), ready.hasPrefix("READY\t") else {
            return false
        }
        let parts = ready.split(separator: "\t")
        if parts.count >= 2, let count = Int(parts[1]) {
            dictEntryCount = count
        }
        otterImage = fetchOtterImage()
        return true
    }

    func stop() {
        if process.isRunning {
            sendRaw("QUIT\n")
            process.terminate()
        }
    }

    func sendKey(vk: UInt16, ascii: UInt8, shift: Bool, ctrl: Bool, alt: Bool) -> EngineState {
        let cmd = "KEY \(vk) \(ascii) \(shift ? 1 : 0) \(ctrl ? 1 : 0) \(alt ? 1 : 0)\n"
        return query(cmd)
    }

    func toggleMode() -> EngineState { query("TOGGLE_MODE\n") }
    func shiftTap() -> EngineState { query("SHIFT_TAP\n") }
    func toggleExpand() -> EngineState { query("TOGGLE_EXPAND\n") }
    func prevPage() -> EngineState { query("PREV_PAGE\n") }
    func nextPage() -> EngineState { query("NEXT_PAGE\n") }
    func selectCandidate(_ idx: Int) -> EngineState { query("SELECT \(idx)\n") }
    func reset() -> EngineState { query("RESET\n") }
    func breakPhrase() { _ = query("BREAK_PHRASE\n") }

    func getConfig() -> (AppConfig?, String?) {
        queryConfig("GET_CONFIG\n")
    }

    func setHotkey(_ id: String) -> (AppConfig?, String?) {
        queryConfig("SET_HOTKEY\t\(escape(id))\n")
    }

    func importDict(path: String, name: String, category: String, weight: Double) -> (AppConfig?, String?) {
        let wStr = String(format: "%.2f", weight)
        return queryConfig("IMPORT_DICT\t\(escape(path))\t\(escape(name))\t\(escape(category))\t\(wStr)\n")
    }

    func toggleDict(id: String, enabled: Bool) -> (AppConfig?, String?) {
        queryConfig("TOGGLE_DICT\t\(escape(id))\t\(enabled ? 1 : 0)\n")
    }

    func removeDict(id: String) -> (AppConfig?, String?) {
        queryConfig("REMOVE_DICT\t\(escape(id))\n")
    }

    func exportTemplates() -> (String?, String?) {
        sendRaw("EXPORT_TEMPLATES\n")
        guard let line = readLine() else { return (nil, "引擎未响应") }
        if line.hasPrefix("EXPORTED\t") {
            return (unescape(String(line.dropFirst(9))), nil)
        }
        if line.hasPrefix("ERR\t") {
            return (nil, unescape(String(line.dropFirst(4))))
        }
        return (nil, "导出失败")
    }

    private func queryConfig(_ cmd: String) -> (AppConfig?, String?) {
        sendRaw(cmd)
        guard let line = readLine() else { return (nil, "引擎未响应") }
        if line.hasPrefix("ERR\t") {
            let err = unescape(String(line.dropFirst(4)))
            return (nil, err)
        }
        guard let cfg = parseConfig(line) else {
            return (nil, "配置解析失败")
        }
        dictEntryCount = cfg.totalEntries
        return (cfg, nil)
    }

    private func escape(_ s: String) -> String {
        var out = ""
        out.reserveCapacity(s.count)
        for ch in s {
            switch ch {
            case "\\": out.append("\\\\")
            case "\t": out.append("\\t")
            case "\n": out.append("\\n")
            case "\r": out.append("\\r")
            default: out.append(ch)
            }
        }
        return out
    }

    private func parseConfig(_ line: String) -> AppConfig? {
        let parts = line.split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
        guard parts.count >= 6, parts[0] == "CONFIG" else { return nil }
        var cfg = AppConfig()
        cfg.baseEntries = Int(parts[1]) ?? 0
        cfg.activeOverlays = Int(parts[2]) ?? 0
        cfg.totalEntries = Int(parts[3]) ?? 0
        cfg.dictsDir = unescape(parts[4])
        let jsonStr = unescape(parts[5])
        if let data = jsonStr.data(using: .utf8),
           let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            if let hk = root["toggle_hotkey"] as? String { cfg.toggleHotkey = hk }
            if let sc = root["input_scheme"] as? String { cfg.inputScheme = sc }
            if let arr = root["dictionaries"] as? [[String: Any]] {
                cfg.dictionaries = arr.compactMap { item in
                    guard let id = item["id"] as? String else { return nil }
                    return DictPackConfig(
                        id: id,
                        name: (item["name"] as? String) ?? id,
                        category: (item["category"] as? String) ?? "自定义词库",
                        enabled: (item["enabled"] as? Bool) ?? true,
                        weight: (item["weight"] as? Double) ?? 2.5,
                        file: (item["file"] as? String) ?? "",
                        entryCount: (item["entry_count"] as? Int) ?? 0,
                        version: (item["version"] as? String) ?? "1.0.0",
                        sha256: (item["sha256"] as? String) ?? "",
                        source: (item["source"] as? String) ?? "local_import"
                    )
                }
            }
        }
        return cfg
    }

    private func query(_ cmd: String) -> EngineState {
        sendRaw(cmd)
        guard let line = readLine() else { return EngineState() }
        return parseState(line)
    }

    private func fetchOtterImage() -> NSImage? {
        sendRaw("OTTER_RGBA\n")
        guard let line = readLine(), line.hasPrefix("OTTER\t") else { return nil }
        let parts = line.split(separator: "\t")
        guard parts.count == 3, let size = Int(parts[1]) else { return nil }
        let hexStr = String(parts[2])
        let expectedLen = size * size * 4
        var bytes = [UInt8]()
        bytes.reserveCapacity(expectedLen)
        var idx = hexStr.startIndex
        while idx < hexStr.endIndex {
            let next = hexStr.index(idx, offsetBy: 2, limitedBy: hexStr.endIndex) ?? hexStr.endIndex
            if let b = UInt8(hexStr[idx..<next], radix: 16) {
                bytes.append(b)
            }
            idx = next
        }
        guard bytes.count == expectedLen else { return nil }
        let data = Data(bytes)
        guard let provider = CGDataProvider(data: data as CFData) else { return nil }
        let cs = CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGBitmapInfo(rawValue: CGImageAlphaInfo.last.rawValue)
        guard let cg = CGImage(
            width: size,
            height: size,
            bitsPerComponent: 8,
            bitsPerPixel: 32,
            bytesPerRow: size * 4,
            space: cs,
            bitmapInfo: bitmapInfo,
            provider: provider,
            decode: nil,
            shouldInterpolate: true,
            intent: .defaultIntent
        ) else { return nil }
        return NSImage(cgImage: cg, size: NSSize(width: size / 2, height: size / 2))
    }

    private func sendRaw(_ s: String) {
        if let d = s.data(using: .utf8) {
            try? stdinPipe.fileHandleForWriting.write(contentsOf: d)
        }
    }

    private func readLine() -> String? {
        let fh = stdoutPipe.fileHandleForReading
        while true {
            if let nlRange = readBuffer.firstRange(of: Data([0x0A])) {
                let lineData = readBuffer.subdata(in: readBuffer.startIndex..<nlRange.lowerBound)
                readBuffer.removeSubrange(readBuffer.startIndex..<nlRange.upperBound)
                return String(data: lineData, encoding: .utf8)
            }
            let chunk = fh.availableData
            if chunk.isEmpty {
                return nil
            }
            readBuffer.append(chunk)
        }
    }

    private func unescape(_ s: String) -> String {
        var out = ""
        out.reserveCapacity(s.count)
        var esc = false
        for ch in s {
            if esc {
                switch ch {
                case "t": out.append("\t")
                case "n": out.append("\n")
                case "r": out.append("\r")
                case "\\": out.append("\\")
                default: out.append(ch)
                }
                esc = false
            } else if ch == "\\" {
                esc = true
            } else {
                out.append(ch)
            }
        }
        return out
    }

    private func parseState(_ line: String) -> EngineState {
        let parts = line.split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
        guard parts.count >= 10, parts[0] == "STATE" else { return EngineState() }
        var st = EngineState()
        st.handled = parts[1] == "1"
        st.chineseMode = parts[2] == "1"
        st.expanded = parts[3] == "1"
        st.page = Int(parts[4]) ?? 0
        st.hasNextPage = parts[5] == "1"
        st.highlightedIndex = Int(parts[6]) ?? 0
        st.totalCandidates = Int(parts[7]) ?? 0
        st.preedit = unescape(parts[8])
        st.commit = unescape(parts[9])
        if parts.count > 10 {
            st.candidates = parts[10...].map(unescape)
        }
        return st
    }
}

// MARK: - Drawing Helpers

func drawGradientRoundedRect(_ rect: NSRect, radius: CGFloat, top: NSColor, bot: NSColor) {
    let path = NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius)
    let grad = NSGradient(starting: top, ending: bot)
    grad?.draw(in: path, angle: -90)
}

func strokeRoundedRect(_ rect: NSRect, radius: CGFloat, lineWidth: CGFloat, color: NSColor) {
    let inset = rect.insetBy(dx: lineWidth * 0.5, dy: lineWidth * 0.5)
    let path = NSBezierPath(roundedRect: inset, xRadius: max(0, radius - lineWidth * 0.5), yRadius: max(0, radius - lineWidth * 0.5))
    path.lineWidth = lineWidth
    color.setStroke()
    path.stroke()
}

enum ChevronDirection { case left, right, up, down }

func drawChevron(center: NSPoint, size: CGFloat, dir: ChevronDirection, color: NSColor) {
    let s = size * 0.5
    let path = NSBezierPath()
    path.lineCapStyle = .round
    path.lineJoinStyle = .round
    path.lineWidth = 1.6
    switch dir {
    case .left:
        path.move(to: NSPoint(x: center.x + s * 0.45, y: center.y + s * 0.85))
        path.line(to: NSPoint(x: center.x - s * 0.45, y: center.y))
        path.line(to: NSPoint(x: center.x + s * 0.45, y: center.y - s * 0.85))
    case .right:
        path.move(to: NSPoint(x: center.x - s * 0.45, y: center.y + s * 0.85))
        path.line(to: NSPoint(x: center.x + s * 0.45, y: center.y))
        path.line(to: NSPoint(x: center.x - s * 0.45, y: center.y - s * 0.85))
    case .up:
        path.move(to: NSPoint(x: center.x - s * 0.85, y: center.y - s * 0.35))
        path.line(to: NSPoint(x: center.x, y: center.y + s * 0.45))
        path.line(to: NSPoint(x: center.x + s * 0.85, y: center.y - s * 0.35))
    case .down:
        path.move(to: NSPoint(x: center.x - s * 0.85, y: center.y + s * 0.35))
        path.line(to: NSPoint(x: center.x, y: center.y - s * 0.45))
        path.line(to: NSPoint(x: center.x + s * 0.85, y: center.y + s * 0.35))
    }
    color.setStroke()
    path.stroke()
}

func drawModePill(rect: NSRect, chinese: Bool, hovered: Bool) {
    let r = rect.height * 0.5
    if chinese {
        drawGradientRoundedRect(
            rect,
            radius: r,
            top: hovered ? Theme.accentHoverTop : Theme.accentTop,
            bot: hovered ? Theme.accentHoverBot : Theme.accentBot
        )
        strokeRoundedRect(rect, radius: r, lineWidth: 1.0, color: Theme.accentBorder)
    } else {
        let bg = hovered ? Theme.modeEnBgHover : Theme.modeEnBg
        let path = NSBezierPath(roundedRect: rect, xRadius: r, yRadius: r)
        bg.setFill()
        path.fill()
        strokeRoundedRect(rect, radius: r, lineWidth: 1.0, color: Theme.modeEnBorder)
    }
    let label = chinese ? "中" : "En"
    let attrs: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: 11, weight: .semibold),
        .foregroundColor: chinese ? NSColor.white : Theme.modeEnText,
    ]
    let str = NSAttributedString(string: label, attributes: attrs)
    let sz = str.size()
    let pt = NSPoint(x: rect.midX - sz.width * 0.5, y: rect.midY - sz.height * 0.5)
    str.draw(at: pt)
}

// MARK: - Candidate Popup Window

enum PopupAction: Equatable {
    case toggleMode
    case toggleExpand
    case prevPage
    case nextPage
    case selectCandidate(Int)
}

final class CandidateView: NSView {
    var state = EngineState()
    var otterImage: NSImage?
    var onAction: ((PopupAction) -> Void)?

    private var trackingArea: NSTrackingArea?
    private var hoverAction: PopupAction?

    private var toggleRect = NSRect.zero
    private var expandRect = NSRect.zero
    private var prevRect = NSRect.zero
    private var nextRect = NSRect.zero
    private var itemRects: [(NSRect, Int)] = []

    static let gridCols = 5
    static let padX: CGFloat = 12
    static let pillPadX: CGFloat = 9
    static let itemGap: CGFloat = 6
    static let idxGap: CGFloat = 3
    static let headerH: CGFloat = 30
    static let rowH: CGFloat = 26
    static let rowGap: CGFloat = 4
    static let rowTopGap: CGFloat = 5
    static let bottomPad: CGFloat = 7
    static let minW: CGFloat = 188
    static let maxW: CGFloat = 740

    override var isFlipped: Bool { true }

    private func fitWidths(_ widths: inout [CGFloat], budget: CGFloat, gap: CGFloat, minW: CGFloat) {
        let n = widths.count
        guard n > 0, budget > 0 else { return }
        let totalGap = CGFloat(max(0, n - 1)) * gap
        let maxItems = max(CGFloat(n), budget - totalGap)
        let sum = widths.reduce(0, +)
        guard sum > maxItems else { return }
        let floorW = max(1, min(minW, maxItems / CGFloat(n)))
        var excess = sum - maxItems
        for _ in 0..<8 where excess > 0.5 {
            let slackTotal = widths.reduce(CGFloat(0)) { $0 + max(0, $1 - floorW) }
            guard slackTotal > 0 else { break }
            for i in 0..<n where excess > 0 {
                let slack = max(0, widths[i] - floorW)
                if slack > 0 {
                    let cut = min(slack, min(excess, (slack / slackTotal) * excess))
                    widths[i] -= cut
                    excess -= cut
                }
            }
        }
    }

    private func fitPreeditTail(_ text: String, font: NSFont, maxW: CGFloat) -> String {
        guard !text.isEmpty, maxW > 0 else { return text }
        if (text as NSString).size(withAttributes: [.font: font]).width <= maxW {
            return text
        }
        let chars = Array(text)
        for start in 1..<chars.count {
            let candidate = "…" + String(chars[start...])
            if (candidate as NSString).size(withAttributes: [.font: font]).width <= maxW {
                return candidate
            }
        }
        return "…" + (chars.last.map(String.init) ?? "")
    }

    func measureCardSize() -> NSSize {
        let preFont = NSFont.systemFont(ofSize: 13, weight: .medium)
        let candBold = NSFont.systemFont(ofSize: 15, weight: .semibold)
        let idxSlotW = (1...5)
            .map { ("\($0)." as NSString).size(withAttributes: [.font: candBold]).width }
            .max() ?? 14

        let preW = (state.preedit as NSString).size(withAttributes: [.font: preFont]).width
        let canExpand = state.totalCandidates > Self.gridCols || state.expanded
        var headerW: CGFloat = 28 + preW + 14 + 30
        if canExpand { headerW += 22 }
        if state.page > 0 || state.hasNextPage { headerW += 40 }

        var maxRowW: CGFloat = 0
        let rowCount = state.expanded ? max(1, (state.candidates.count + Self.gridCols - 1) / Self.gridCols) : 1

        if state.expanded {
            var colW = [CGFloat](repeating: 0, count: Self.gridCols)
            for (i, text) in state.candidates.enumerated() {
                let col = i % Self.gridCols
                let txtW = (text as NSString).size(withAttributes: [.font: candBold]).width
                colW[col] = max(colW[col], Self.pillPadX + idxSlotW + Self.idxGap + txtW + Self.pillPadX)
            }
            maxRowW = colW.reduce(0, +) + CGFloat(Self.gridCols - 1) * Self.itemGap
        } else {
            for (i, text) in state.candidates.enumerated() {
                if i > 0 { maxRowW += Self.itemGap }
                let idxStr = "\(i + 1)."
                let idxW = (idxStr as NSString).size(withAttributes: [.font: candBold]).width + Self.idxGap
                let txtW = (text as NSString).size(withAttributes: [.font: candBold]).width
                maxRowW += Self.pillPadX + idxW + txtW + Self.pillPadX
            }
        }

        let w = min(Self.maxW, max(Self.minW, max(headerW, maxRowW) + Self.padX * 2))
        let h = state.expanded
            ? Self.headerH + Self.rowTopGap + CGFloat(rowCount) * Self.rowH + CGFloat(max(0, rowCount - 1)) * Self.rowGap + Self.bottomPad
            : Self.headerH + Self.rowTopGap + Self.rowH + Self.bottomPad
        return NSSize(width: ceil(w), height: ceil(h))
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let ta = trackingArea { removeTrackingArea(ta) }
        let ta = NSTrackingArea(rect: bounds, options: [.mouseMoved, .mouseEnteredAndExited, .activeAlways], owner: self, userInfo: nil)
        addTrackingArea(ta)
        trackingArea = ta
    }

    private func hitTestAction(_ pt: NSPoint) -> PopupAction? {
        if toggleRect.contains(pt) { return .toggleMode }
        if expandRect.contains(pt) { return .toggleExpand }
        if prevRect.contains(pt) { return .prevPage }
        if nextRect.contains(pt) { return .nextPage }
        for (r, idx) in itemRects where r.contains(pt) {
            return .selectCandidate(idx)
        }
        return nil
    }

    override func mouseMoved(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        let next = hitTestAction(pt)
        if next != hoverAction {
            hoverAction = next
            needsDisplay = true
        }
        if next != nil { NSCursor.pointingHand.set() } else { NSCursor.arrow.set() }
    }

    override func mouseExited(with event: NSEvent) {
        if hoverAction != nil {
            hoverAction = nil
            needsDisplay = true
        }
        NSCursor.arrow.set()
    }

    override func mouseUp(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        if let action = hitTestAction(pt) {
            onAction?(action)
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        let card = bounds
        let radius: CGFloat = 15

        drawGradientRoundedRect(card, radius: radius, top: Theme.cardBgTop, bot: Theme.cardBgBot)
        strokeRoundedRect(card, radius: radius, lineWidth: 1.0, color: Theme.cardBorder)

        // Hairline divider
        let div = NSBezierPath()
        div.move(to: NSPoint(x: Self.padX, y: Self.headerH))
        div.line(to: NSPoint(x: card.width - Self.padX, y: Self.headerH))
        div.lineWidth = 1.0
        Theme.divider.setStroke()
        div.stroke()

        // Otter badge
        let badgeSize: CGFloat = 19
        let badgeRect = NSRect(x: Self.padX, y: (Self.headerH - badgeSize) * 0.5, width: badgeSize, height: badgeSize)
        if let img = otterImage {
            img.draw(in: badgeRect)
        } else {
            Theme.accentTop.setFill()
            NSBezierPath(ovalIn: badgeRect).fill()
        }

        // Right controls: [中/En]  [▾/▴]  [>] [<]
        let modeW: CGFloat = 28
        let modeH: CGFloat = 18
        toggleRect = NSRect(x: card.width - Self.padX - modeW, y: (Self.headerH - modeH) * 0.5, width: modeW, height: modeH)
        drawModePill(rect: toggleRect, chinese: state.chineseMode, hovered: hoverAction == .toggleMode)

        var cursorX = toggleRect.minX - 6
        let canExpand = state.totalCandidates > Self.gridCols || state.expanded
        if canExpand {
            expandRect = NSRect(x: cursorX - 18, y: (Self.headerH - 18) * 0.5, width: 18, height: 18)
            if hoverAction == .toggleExpand {
                let hp = NSBezierPath(roundedRect: expandRect, xRadius: 5, yRadius: 5)
                Theme.hoverPill.setFill()
                hp.fill()
            }
            let dir: ChevronDirection = state.expanded ? .up : .down
            drawChevron(center: NSPoint(x: expandRect.midX, y: expandRect.midY), size: 7.5, dir: dir, color: hoverAction == .toggleExpand ? Theme.iconHover : Theme.iconNormal)
            cursorX = expandRect.minX - 4
        } else {
            expandRect = .zero
        }

        if state.page > 0 || state.hasNextPage {
            nextRect = NSRect(x: cursorX - 16, y: (Self.headerH - 18) * 0.5, width: 16, height: 18)
            if hoverAction == .nextPage && state.hasNextPage {
                Theme.hoverPill.setFill()
                NSBezierPath(roundedRect: nextRect, xRadius: 5, yRadius: 5).fill()
            }
            let nextColor = state.hasNextPage ? (hoverAction == .nextPage ? Theme.iconHover : Theme.iconNormal) : Theme.iconDisabled
            drawChevron(center: NSPoint(x: nextRect.midX, y: nextRect.midY), size: 7.5, dir: .right, color: nextColor)

            prevRect = NSRect(x: nextRect.minX - 18, y: (Self.headerH - 18) * 0.5, width: 16, height: 18)
            if hoverAction == .prevPage && state.page > 0 {
                Theme.hoverPill.setFill()
                NSBezierPath(roundedRect: prevRect, xRadius: 5, yRadius: 5).fill()
            }
            let prevColor = state.page > 0 ? (hoverAction == .prevPage ? Theme.iconHover : Theme.iconNormal) : Theme.iconDisabled
            drawChevron(center: NSPoint(x: prevRect.midX, y: prevRect.midY), size: 7.5, dir: .left, color: prevColor)
            cursorX = prevRect.minX - 8
        } else {
            prevRect = .zero
            nextRect = .zero
        }

        // Preedit (left-trimmed with `…` if wider than available header space)
        let preFont = NSFont.systemFont(ofSize: 13, weight: .medium)
        let preX = badgeRect.maxX + 8
        let preMaxW = max(20, cursorX - preX)
        let fittedPre = fitPreeditTail(state.preedit, font: preFont, maxW: preMaxW)
        let prePara = NSMutableParagraphStyle()
        prePara.lineBreakMode = .byTruncatingTail
        let preAttrs: [NSAttributedString.Key: Any] = [
            .font: preFont,
            .foregroundColor: Theme.preeditText,
            .paragraphStyle: prePara,
        ]
        let preStr = NSAttributedString(string: fittedPre, attributes: preAttrs)
        let preSz = preStr.size()
        preStr.draw(in: NSRect(x: preX, y: (Self.headerH - preSz.height) * 0.5, width: preMaxW, height: preSz.height + 2))

        // Candidates
        itemRects.removeAll(keepingCapacity: true)
        let candFont = NSFont.systemFont(ofSize: 15, weight: .regular)
        let candBold = NSFont.systemFont(ofSize: 15, weight: .semibold)
        let idxSlotW = (1...5)
            .map { ("\($0)." as NSString).size(withAttributes: [.font: candBold]).width }
            .max() ?? 14
        let rowStartY = Self.headerH + Self.rowTopGap
        let pillRadius: CGFloat = 9
        let availW = card.width - Self.padX * 2
        let minItemW: CGFloat = 46

        if state.expanded {
            let activeRow = state.highlightedIndex / Self.gridCols
            var colW = [CGFloat](repeating: 0, count: Self.gridCols)
            for (i, text) in state.candidates.enumerated() {
                let col = i % Self.gridCols
                let txtW = (text as NSString).size(withAttributes: [.font: candBold]).width
                colW[col] = max(colW[col], Self.pillPadX + idxSlotW + Self.idxGap + txtW + Self.pillPadX)
            }
            let usedCols = min(Self.gridCols, state.candidates.count)
            if usedCols > 0 {
                var slice = Array(colW[0..<usedCols])
                fitWidths(&slice, budget: availW, gap: Self.itemGap, minW: minItemW)
                for c in 0..<usedCols { colW[c] = slice[c] }
            }
            var colX = [CGFloat](repeating: Self.padX, count: Self.gridCols)
            for c in 1..<Self.gridCols {
                colX[c] = colX[c - 1] + colW[c - 1] + Self.itemGap
            }
            for (i, text) in state.candidates.enumerated() {
                let row = i / Self.gridCols
                let col = i % Self.gridCols
                let r = NSRect(x: colX[col], y: rowStartY + CGFloat(row) * (Self.rowH + Self.rowGap), width: min(colW[col], card.width - Self.padX - colX[col]), height: Self.rowH)
                itemRects.append((r, i))
                drawCandidatePill(
                    rect: r,
                    radius: pillRadius,
                    isActive: i == state.highlightedIndex,
                    isHovered: hoverAction == .selectCandidate(i),
                    displayIdx: row == activeRow ? col + 1 : nil,
                    reservedIdxSlotW: idxSlotW,
                    text: text,
                    font: i == state.highlightedIndex ? candBold : candFont
                )
            }
        } else {
            var widths = [CGFloat]()
            widths.reserveCapacity(state.candidates.count)
            for (i, text) in state.candidates.enumerated() {
                let idxStr = "\(i + 1)."
                let idxW = (idxStr as NSString).size(withAttributes: [.font: candBold]).width
                let txtW = (text as NSString).size(withAttributes: [.font: candBold]).width
                widths.append(Self.pillPadX + idxW + Self.idxGap + txtW + Self.pillPadX)
            }
            fitWidths(&widths, budget: availW, gap: Self.itemGap, minW: minItemW)

            var x = Self.padX
            for (i, text) in state.candidates.enumerated() {
                let isActive = i == state.highlightedIndex
                let font = isActive ? candBold : candFont
                let w = min(widths[i], card.width - Self.padX - x)
                let r = NSRect(x: x, y: rowStartY, width: max(0, w), height: Self.rowH)
                itemRects.append((r, i))
                drawCandidatePill(
                    rect: r,
                    radius: pillRadius,
                    isActive: isActive,
                    isHovered: hoverAction == .selectCandidate(i),
                    displayIdx: i + 1,
                    reservedIdxSlotW: nil,
                    text: text,
                    font: font
                )
                x += widths[i] + Self.itemGap
            }
        }
    }

    private func drawCandidatePill(rect: NSRect, radius: CGFloat, isActive: Bool, isHovered: Bool, displayIdx: Int?, reservedIdxSlotW: CGFloat?, text: String, font: NSFont) {
        if isActive {
            drawGradientRoundedRect(
                rect,
                radius: radius,
                top: isHovered ? Theme.accentHoverTop : Theme.accentTop,
                bot: isHovered ? Theme.accentHoverBot : Theme.accentBot
            )
            strokeRoundedRect(rect, radius: radius, lineWidth: 1.0, color: Theme.accentBorder)
        } else if isHovered {
            Theme.hoverPill.setFill()
            NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
            strokeRoundedRect(rect, radius: radius, lineWidth: 1.0, color: Theme.hoverPillBorder)
        }

        var x = rect.minX + Self.pillPadX
        if let slotW = reservedIdxSlotW {
            if let num = displayIdx {
                let idxStr = NSAttributedString(
                    string: "\(num).",
                    attributes: [
                        .font: font,
                        .foregroundColor: isActive ? Theme.idxActive : Theme.idxNormal,
                    ]
                )
                let sz = idxStr.size()
                idxStr.draw(at: NSPoint(x: x + max(0, slotW - sz.width), y: rect.midY - sz.height * 0.5))
            }
            x += slotW + Self.idxGap
        } else if let num = displayIdx {
            let idxStr = NSAttributedString(
                string: "\(num).",
                attributes: [
                    .font: font,
                    .foregroundColor: isActive ? Theme.idxActive : Theme.idxNormal,
                ]
            )
            let sz = idxStr.size()
            idxStr.draw(at: NSPoint(x: x, y: rect.midY - sz.height * 0.5))
            x += sz.width + Self.idxGap
        }
        let maxTextW = max(0, rect.maxX - Self.pillPadX - x)
        let para = NSMutableParagraphStyle()
        para.lineBreakMode = .byTruncatingTail
        let txtStr = NSAttributedString(
            string: text,
            attributes: [
                .font: font,
                .foregroundColor: isActive ? Theme.textActive : Theme.textNormal,
                .paragraphStyle: para,
            ]
        )
        let sz = txtStr.size()
        txtStr.draw(in: NSRect(x: x, y: rect.midY - sz.height * 0.5, width: maxTextW, height: sz.height + 2))
    }
}

// MARK: - Floating Capsule Status Bar

final class StatusBarView: NSView {
    var chineseMode = true
    var otterImage: NSImage?
    var onToggleMode: (() -> Void)?
    var onMinimize: (() -> Void)?
    var onOpenSettings: (() -> Void)?
    var onQuit: (() -> Void)?

    private var hoverToggle = false
    private var hoverMinimize = false
    private var hoverClose = false
    private var trackingArea: NSTrackingArea?
    private var toggleRect = NSRect(x: 94, y: 10, width: 38, height: 18)
    private var minimizeRect = NSRect(x: 139, y: 9, width: 20, height: 20)
    private var closeRect = NSRect(x: 163, y: 9, width: 20, height: 20)
    private var dragOrigin = NSPoint.zero
    private var dragging = false

    override var isFlipped: Bool { true }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let ta = trackingArea { removeTrackingArea(ta) }
        let ta = NSTrackingArea(rect: bounds, options: [.mouseMoved, .mouseEnteredAndExited, .activeAlways], owner: self, userInfo: nil)
        addTrackingArea(ta)
        trackingArea = ta
    }

    override func mouseMoved(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        let nt = toggleRect.contains(pt)
        let nm = minimizeRect.contains(pt)
        let nc = closeRect.contains(pt)
        if nt != hoverToggle || nm != hoverMinimize || nc != hoverClose {
            hoverToggle = nt
            hoverMinimize = nm
            hoverClose = nc
            needsDisplay = true
        }
        if nt || nm || nc { NSCursor.pointingHand.set() } else { NSCursor.openHand.set() }
    }

    override func mouseExited(with event: NSEvent) {
        hoverToggle = false
        hoverMinimize = false
        hoverClose = false
        needsDisplay = true
        NSCursor.arrow.set()
    }

    override func mouseDown(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        if toggleRect.contains(pt) {
            onToggleMode?()
            return
        }
        if minimizeRect.contains(pt) {
            onMinimize?()
            return
        }
        if closeRect.contains(pt) {
            onQuit?()
            return
        }
        dragging = true
        dragOrigin = event.locationInWindow
    }

    override func rightMouseDown(with event: NSEvent) {
        let menu = NSMenu()
        let toggleItem = NSMenuItem(
            title: chineseMode ? "切换为英文 (En)" : "切换为中文 (中)",
            action: #selector(handleContextToggle),
            keyEquivalent: ""
        )
        toggleItem.target = self
        menu.addItem(toggleItem)

        let minItem = NSMenuItem(
            title: "收起到顶部菜单栏",
            action: #selector(handleContextMinimize),
            keyEquivalent: ""
        )
        minItem.target = self
        menu.addItem(minItem)

        let settingsItem = NSMenuItem(
            title: "设置（词库 / 快捷键）…",
            action: #selector(handleContextSettings),
            keyEquivalent: ""
        )
        settingsItem.target = self
        menu.addItem(settingsItem)

        menu.addItem(NSMenuItem.separator())

        let quitItem = NSMenuItem(
            title: "退出小水獭",
            action: #selector(handleContextQuit),
            keyEquivalent: ""
        )
        quitItem.target = self
        menu.addItem(quitItem)

        NSMenu.popUpContextMenu(menu, with: event, for: self)
    }

    @objc private func handleContextToggle() { onToggleMode?() }
    @objc private func handleContextMinimize() { onMinimize?() }
    @objc private func handleContextSettings() { onOpenSettings?() }
    @objc private func handleContextQuit() { onQuit?() }

    override func mouseDragged(with event: NSEvent) {
        guard dragging, let win = window else { return }
        let loc = NSEvent.mouseLocation
        win.setFrameOrigin(NSPoint(x: loc.x - dragOrigin.x, y: loc.y - dragOrigin.y))
    }

    override func mouseUp(with event: NSEvent) {
        dragging = false
    }

    override func draw(_ dirtyRect: NSRect) {
        let r = bounds.height * 0.5
        drawGradientRoundedRect(bounds, radius: r, top: Theme.cardBgTop, bot: Theme.cardBgBot)
        strokeRoundedRect(bounds, radius: r, lineWidth: 1.0, color: Theme.cardBorder)

        // Otter badge
        let badgeRect = NSRect(x: 11, y: 7, width: 24, height: 24)
        if let img = otterImage { img.draw(in: badgeRect) }

        // Brand text
        let label = NSAttributedString(
            string: "小水獭",
            attributes: [
                .font: NSFont.systemFont(ofSize: 13, weight: .semibold),
                .foregroundColor: Theme.brandText,
            ]
        )
        let sz = label.size()
        label.draw(at: NSPoint(x: 40, y: (bounds.height - sz.height) * 0.5))

        // Vertical divider
        let div = NSBezierPath()
        div.move(to: NSPoint(x: 86, y: 10))
        div.line(to: NSPoint(x: 86, y: bounds.height - 10))
        div.lineWidth = 1.0
        Theme.divider.setStroke()
        div.stroke()

        // Mode pill
        drawModePill(rect: toggleRect, chinese: chineseMode, hovered: hoverToggle)

        // Minimize / collapse to menu bar `—`
        if hoverMinimize {
            Theme.hoverPill.setFill()
            NSBezierPath(ovalIn: minimizeRect).fill()
        }
        let mx = minimizeRect.midX
        let my = minimizeRect.midY
        let ms: CGFloat = 4.2
        let mp = NSBezierPath()
        mp.lineCapStyle = .round
        mp.lineWidth = 1.6
        mp.move(to: NSPoint(x: mx - ms, y: my))
        mp.line(to: NSPoint(x: mx + ms, y: my))
        (hoverMinimize ? Theme.iconHover : Theme.iconNormal).setStroke()
        mp.stroke()

        // Close ×
        if hoverClose {
            Theme.closeHoverBg.setFill()
            NSBezierPath(ovalIn: closeRect).fill()
        }
        let cx = closeRect.midX
        let cy = closeRect.midY
        let s: CGFloat = 3.8
        let xp = NSBezierPath()
        xp.lineCapStyle = .round
        xp.lineWidth = 1.5
        xp.move(to: NSPoint(x: cx - s, y: cy - s))
        xp.line(to: NSPoint(x: cx + s, y: cy + s))
        xp.move(to: NSPoint(x: cx + s, y: cy - s))
        xp.line(to: NSPoint(x: cx - s, y: cy + s))
        (hoverClose ? Theme.closeHoverFg : Theme.iconNormal).setStroke()
        xp.stroke()
    }
}

// MARK: - Interactive Test Editor

final class LutraTextView: NSTextView {
    var onKey: ((NSEvent) -> Bool)?
    var onToggleHotkey: (() -> Void)?
    var toggleHotkeyMode: String = "shift"
    private var soloPendingKeyCode: UInt16?

    override func keyDown(with event: NSEvent) {
        soloPendingKeyCode = nil
        let mods = event.modifierFlags.intersection([.shift, .control, .option, .command])
        if toggleHotkeyMode == "ctrl_space" && event.keyCode == 49 && mods == [.control] {
            onToggleHotkey?()
            return
        }
        if let handler = onKey, handler(event) {
            return
        }
        super.keyDown(with: event)
    }

    override func flagsChanged(with event: NSEvent) {
        let kc = event.keyCode
        let mods = event.modifierFlags.intersection([.shift, .control, .option, .command])
        let targetFlag: NSEvent.ModifierFlags?
        switch toggleHotkeyMode {
        case "shift":
            targetFlag = (kc == 56 || kc == 60) ? .shift : nil
        case "lshift":
            targetFlag = (kc == 56) ? .shift : nil
        case "rshift":
            targetFlag = (kc == 60) ? .shift : nil
        case "ctrl":
            targetFlag = (kc == 59 || kc == 62) ? .control : nil
        case "lctrl":
            targetFlag = (kc == 59) ? .control : nil
        case "rctrl":
            targetFlag = (kc == 62) ? .control : nil
        default:
            targetFlag = nil
        }

        if let flag = targetFlag {
            if mods == [flag] {
                soloPendingKeyCode = kc
            } else if mods.isEmpty && soloPendingKeyCode == kc {
                soloPendingKeyCode = nil
                onToggleHotkey?()
            } else {
                soloPendingKeyCode = nil
            }
        } else {
            soloPendingKeyCode = nil
        }
        super.flagsChanged(with: event)
    }

    func caretScreenRect() -> NSRect {
        guard let win = window, let lm = layoutManager, let tc = textContainer else {
            return NSRect(x: 200, y: 400, width: 2, height: 22)
        }
        let range = selectedRange()
        let glyphIdx = lm.glyphIndexForCharacter(at: range.location)
        var rect: NSRect
        if textStorage?.length == 0 || range.location >= (textStorage?.length ?? 0) {
            let extra = lm.extraLineFragmentRect
            if extra.height > 0 && (textStorage?.length == 0 || (string as NSString).hasSuffix("\n")) {
                rect = NSRect(x: extra.minX, y: extra.minY, width: 2, height: extra.height)
            } else if textStorage?.length ?? 0 > 0 {
                let prevGlyph = lm.glyphIndexForCharacter(at: max(0, range.location - 1))
                let br = lm.boundingRect(forGlyphRange: NSRange(location: prevGlyph, length: 1), in: tc)
                rect = NSRect(x: br.maxX, y: br.minY, width: 2, height: max(20, br.height))
            } else {
                rect = NSRect(x: 0, y: 0, width: 2, height: 24)
            }
        } else {
            let br = lm.boundingRect(forGlyphRange: NSRange(location: glyphIdx, length: 1), in: tc)
            rect = NSRect(x: br.minX, y: br.minY, width: 2, height: max(20, br.height))
        }
        let origin = textContainerOrigin
        rect.origin.x += origin.x
        rect.origin.y += origin.y
        let winRect = convert(rect, to: nil)
        return win.convertToScreen(winRect)
    }
}

// MARK: - Native Settings Window

final class SettingsWindowController: NSObject, NSWindowDelegate {
    private let bridge: LutraBridge
    private let onConfigUpdated: (AppConfig) -> Void
    private var window: NSWindow!
    private var hotkeyPopup: NSPopUpButton!
    private var summaryLabel: NSTextField!
    private var listStack: NSStackView!
    private var nameField: NSTextField!
    private var categoryPopup: NSPopUpButton!
    private var weightPopup: NSPopUpButton!
    private var statusLabel: NSTextField!
    private var currentConfig = AppConfig()

    init(bridge: LutraBridge, onConfigUpdated: @escaping (AppConfig) -> Void) {
        self.bridge = bridge
        self.onConfigUpdated = onConfigUpdated
        super.init()
        buildWindow()
    }

    func show(config: AppConfig) {
        applyConfig(config)
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    private func buildWindow() {
        let w: CGFloat = 620
        let h: CGFloat = 580
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: w, height: h),
            styleMask: [.titled, .closable, .miniaturizable],
            backing: .buffered,
            defer: false
        )
        window.title = "小水獭输入法 Lutra · 设置"
        window.backgroundColor = Theme.editorBg
        window.appearance = NSAppearance(named: .darkAqua)
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()

        let root = NSView(frame: NSRect(x: 0, y: 0, width: w, height: h))
        root.wantsLayer = true
        root.layer?.backgroundColor = Theme.editorBg.cgColor
        window.contentView = root

        let pad: CGFloat = 20
        let cardW = w - pad * 2
        var y = h - 20

        // --- Card 1: 快捷键设置 ---
        let card1H: CGFloat = 104
        y -= card1H
        let card1 = makeCard(frame: NSRect(x: pad, y: y, width: cardW, height: card1H))
        root.addSubview(card1)

        let sec1 = makeTitle("一、快捷键设置（中 / 英文切换）", frame: NSRect(x: 16, y: card1H - 30, width: cardW - 32, height: 20))
        card1.addSubview(sec1)

        let hkLabel = makeLabel("切换快捷键：", frame: NSRect(x: 16, y: card1H - 64, width: 92, height: 22))
        card1.addSubview(hkLabel)

        hotkeyPopup = NSPopUpButton(frame: NSRect(x: 108, y: card1H - 68, width: 250, height: 28), pullsDown: false)
        for opt in kToggleHotkeyOptions {
            hotkeyPopup.addItem(withTitle: opt.label)
        }
        hotkeyPopup.target = self
        hotkeyPopup.action = #selector(handleHotkeyChanged)
        card1.addSubview(hotkeyPopup)

        let hkHint = makeHint("单按 Shift / Ctrl 在松开时切换；Ctrl + Space 将直接拦截组合键。修改立即生效。", frame: NSRect(x: 16, y: 12, width: cardW - 32, height: 18))
        card1.addSubview(hkHint)

        y -= 14

        // --- Card 2: 输入方案 ---
        let card2H: CGFloat = 68
        y -= card2H
        let card2 = makeCard(frame: NSRect(x: pad, y: y, width: cardW, height: card2H))
        root.addSubview(card2)

        let sec2 = makeTitle("二、输入方案", frame: NSRect(x: 16, y: card2H - 28, width: cardW - 32, height: 20))
        card2.addSubview(sec2)

        let schemeDesc = makeLabel("当前方案：全拼   ·   双拼（小鹤 / 微软 / 自然码）与 五笔 86/98 将在后续阶段接入", frame: NSRect(x: 16, y: 14, width: cardW - 32, height: 20))
        schemeDesc.textColor = Theme.editorHint
        card2.addSubview(schemeDesc)

        y -= 14

        // --- Card 3: 词库管理 ---
        let card3H = y - 48
        y -= card3H
        let card3 = makeCard(frame: NSRect(x: pad, y: y, width: cardW, height: card3H))
        root.addSubview(card3)

        let sec3 = makeTitle("三、词库管理（泰康词库 / 部门词库 / 自定义词库）", frame: NSRect(x: 16, y: card3H - 30, width: cardW - 32, height: 20))
        card3.addSubview(sec3)

        summaryLabel = makeHint("", frame: NSRect(x: 16, y: card3H - 52, width: cardW - 32, height: 18))
        card3.addSubview(summaryLabel)

        // Scrollable pack list
        let scrollH = card3H - 150
        let scroll = NSScrollView(frame: NSRect(x: 16, y: 92, width: cardW - 32, height: max(110, scrollH)))
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = true
        scroll.backgroundColor = Theme.editorBg
        scroll.wantsLayer = true
        scroll.layer?.cornerRadius = 8
        scroll.layer?.borderWidth = 1
        scroll.layer?.borderColor = Theme.divider.cgColor

        let docContainer = FlippedClipView(frame: NSRect(x: 0, y: 0, width: cardW - 34, height: max(110, scrollH)))
        listStack = NSStackView(frame: NSRect(x: 0, y: 0, width: cardW - 34, height: 10))
        listStack.orientation = .vertical
        listStack.alignment = .leading
        listStack.spacing = 6
        listStack.edgeInsets = NSEdgeInsets(top: 8, left: 8, bottom: 8, right: 8)
        listStack.translatesAutoresizingMaskIntoConstraints = false
        docContainer.addSubview(listStack)
        NSLayoutConstraint.activate([
            listStack.leadingAnchor.constraint(equalTo: docContainer.leadingAnchor),
            listStack.trailingAnchor.constraint(equalTo: docContainer.trailingAnchor),
            listStack.topAnchor.constraint(equalTo: docContainer.topAnchor),
        ])
        scroll.documentView = docContainer
        card3.addSubview(scroll)

        // Import metadata inputs
        nameField = NSTextField(frame: NSRect(x: 16, y: 52, width: 170, height: 24))
        nameField.placeholderString = "词库名称（留空取文件名）"
        nameField.font = NSFont.systemFont(ofSize: 12)
        card3.addSubview(nameField)

        categoryPopup = NSPopUpButton(frame: NSRect(x: 194, y: 50, width: 112, height: 26), pullsDown: false)
        for cat in kDictCategories { categoryPopup.addItem(withTitle: cat) }
        card3.addSubview(categoryPopup)

        weightPopup = NSPopUpButton(frame: NSRect(x: 312, y: 50, width: 174, height: 26), pullsDown: false)
        for opt in kDictWeights { weightPopup.addItem(withTitle: opt.label) }
        card3.addSubview(weightPopup)

        // Buttons row
        let importBtn = NSButton(title: "导入词库…", target: self, action: #selector(handleImportClicked))
        importBtn.bezelStyle = .rounded
        importBtn.contentTintColor = Theme.accentTop
        importBtn.frame = NSRect(x: 16, y: 12, width: 104, height: 28)
        card3.addSubview(importBtn)

        let exportTplBtn = NSButton(title: "导出模板…", target: self, action: #selector(handleExportTemplates))
        exportTplBtn.bezelStyle = .rounded
        exportTplBtn.frame = NSRect(x: 128, y: 12, width: 104, height: 28)
        card3.addSubview(exportTplBtn)

        let openDirBtn = NSButton(title: "打开词库目录", target: self, action: #selector(handleOpenDictsDir))
        openDirBtn.bezelStyle = .rounded
        openDirBtn.frame = NSRect(x: 240, y: 12, width: 112, height: 28)
        card3.addSubview(openDirBtn)

        let fmtHint = makeHint("支持 TSV / .txt / Rime .dict.yaml / .ltrd", frame: NSRect(x: 362, y: 16, width: cardW - 376, height: 18))
        card3.addSubview(fmtHint)

        // Bottom status bar
        statusLabel = makeHint("词库修改与快捷键切换均为毫秒级热加载，无需重启。", frame: NSRect(x: pad, y: 16, width: cardW, height: 20))
        root.addSubview(statusLabel)
    }

    private func makeCard(frame: NSRect) -> NSView {
        let v = NSView(frame: frame)
        v.wantsLayer = true
        v.layer?.backgroundColor = Theme.editorSurface.cgColor
        v.layer?.cornerRadius = 12
        v.layer?.borderWidth = 1
        v.layer?.borderColor = Theme.cardBorder.cgColor
        return v
    }

    private func makeTitle(_ text: String, frame: NSRect) -> NSTextField {
        let f = NSTextField(labelWithString: text)
        f.font = NSFont.systemFont(ofSize: 13.5, weight: .semibold)
        f.textColor = Theme.brandText
        f.frame = frame
        return f
    }

    private func makeLabel(_ text: String, frame: NSRect) -> NSTextField {
        let f = NSTextField(labelWithString: text)
        f.font = NSFont.systemFont(ofSize: 12.5, weight: .regular)
        f.textColor = Theme.textNormal
        f.frame = frame
        return f
    }

    private func makeHint(_ text: String, frame: NSRect) -> NSTextField {
        let f = NSTextField(labelWithString: text)
        f.font = NSFont.systemFont(ofSize: 11.5, weight: .regular)
        f.textColor = Theme.editorHint
        f.frame = frame
        return f
    }

    func applyConfig(_ cfg: AppConfig) {
        currentConfig = cfg
        if let idx = kToggleHotkeyOptions.firstIndex(where: { $0.id == cfg.toggleHotkey }) {
            hotkeyPopup.selectItem(at: idx)
        }
        let extraEntries = cfg.dictionaries.filter { $0.enabled }.reduce(0) { $0 + $1.entryCount }
        summaryLabel.stringValue = "基础离线词库：\(cfg.baseEntries) 条  ·  已启用扩展词库：\(cfg.activeOverlays) 个（+\(extraEntries) 条）  ·  总计：\(cfg.totalEntries) 条"
        rebuildDictList()
    }

    private func rebuildDictList() {
        for v in listStack.arrangedSubviews {
            listStack.removeArrangedSubview(v)
            v.removeFromSuperview()
        }

        let rowW: CGFloat = 528
        if currentConfig.dictionaries.isEmpty {
            let empty = NSTextField(labelWithString: "暂未导入扩展词库。点击下方「导入词库…」添加泰康词库、部门词库或自定义词表。")
            empty.font = NSFont.systemFont(ofSize: 12)
            empty.textColor = Theme.editorHint
            listStack.addArrangedSubview(empty)
        } else {
            for (idx, pack) in currentConfig.dictionaries.enumerated() {
                let row = NSView(frame: NSRect(x: 0, y: 0, width: rowW, height: 42))
                row.wantsLayer = true
                row.layer?.backgroundColor = Theme.editorSurface.cgColor
                row.layer?.cornerRadius = 8
                row.layer?.borderWidth = 1
                row.layer?.borderColor = Theme.divider.cgColor
                row.translatesAutoresizingMaskIntoConstraints = false
                NSLayoutConstraint.activate([
                    row.widthAnchor.constraint(equalToConstant: rowW),
                    row.heightAnchor.constraint(equalToConstant: 42),
                ])

                let check = NSButton(checkboxWithTitle: "", target: self, action: #selector(handleTogglePack(_:)))
                check.state = pack.enabled ? .on : .off
                check.tag = idx
                check.frame = NSRect(x: 10, y: 11, width: 22, height: 20)
                row.addSubview(check)

                let titleLbl = NSTextField(labelWithString: "\(pack.name)  [\(pack.category)]")
                titleLbl.font = NSFont.systemFont(ofSize: 13, weight: .semibold)
                titleLbl.textColor = pack.enabled ? Theme.textNormal : Theme.editorHint
                titleLbl.frame = NSRect(x: 34, y: 20, width: 410, height: 18)
                row.addSubview(titleLbl)

                let shortHash = String(pack.sha256.prefix(8))
                let srcTag = pack.source == "managed_sync" ? "推送" : "本地"
                let metaLbl = NSTextField(labelWithString: "\(pack.entryCount) 词 · 权重 \(String(format: "%.1f", pack.weight)) · v\(pack.version) (\(srcTag)) · sha256:\(shortHash)")
                metaLbl.font = NSFont.systemFont(ofSize: 11)
                metaLbl.textColor = Theme.editorHint
                metaLbl.frame = NSRect(x: 34, y: 4, width: 410, height: 15)
                row.addSubview(metaLbl)

                let delBtn = NSButton(title: "删除", target: self, action: #selector(handleDeletePack(_:)))
                delBtn.bezelStyle = .rounded
                delBtn.tag = idx
                delBtn.frame = NSRect(x: rowW - 64, y: 8, width: 54, height: 26)
                row.addSubview(delBtn)

                listStack.addArrangedSubview(row)
            }
        }

        if let doc = listStack.superview {
            let contentH = max(120, CGFloat(max(1, currentConfig.dictionaries.count)) * 48 + 20)
            doc.frame = NSRect(x: 0, y: 0, width: rowW + 18, height: contentH)
        }
    }

    @objc private func handleHotkeyChanged() {
        let idx = hotkeyPopup.indexOfSelectedItem
        guard idx >= 0 && idx < kToggleHotkeyOptions.count else { return }
        let opt = kToggleHotkeyOptions[idx]
        let (cfg, err) = bridge.setHotkey(opt.id)
        if let cfg = cfg {
            applyConfig(cfg)
            onConfigUpdated(cfg)
            statusLabel.stringValue = "已更新中/英文切换快捷键：\(opt.label)（已立即生效）"
        } else if let err = err {
            statusLabel.stringValue = "更新快捷键失败：\(err)"
        }
    }

    @objc private func handleImportClicked() {
        let panel = NSOpenPanel()
        panel.title = "选择要导入的词库文件（TSV / 纯汉字 TXT / Rime YAML / .ltrd）"
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.canChooseFiles = true
        guard panel.runModal() == .OK, let url = panel.url else { return }

        let customName = nameField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let catIdx = max(0, categoryPopup.indexOfSelectedItem)
        let cat = kDictCategories[min(catIdx, kDictCategories.count - 1)]
        let wtIdx = max(0, weightPopup.indexOfSelectedItem)
        let weight = kDictWeights[min(wtIdx, kDictWeights.count - 1)].value

        let (cfg, err) = bridge.importDict(path: url.path, name: customName, category: cat, weight: weight)
        if let cfg = cfg {
            nameField.stringValue = ""
            applyConfig(cfg)
            onConfigUpdated(cfg)
            if let last = cfg.dictionaries.last {
                statusLabel.stringValue = "已导入「\(last.name)」（\(last.category)，\(last.entryCount) 词，已自动启用并热加载）"
            }
        } else if let err = err {
            statusLabel.stringValue = "导入失败：\(err)"
        }
    }

    @objc private func handleTogglePack(_ sender: NSButton) {
        let idx = sender.tag
        guard idx >= 0 && idx < currentConfig.dictionaries.count else { return }
        let pack = currentConfig.dictionaries[idx]
        let nextEnabled = sender.state == .on
        let (cfg, err) = bridge.toggleDict(id: pack.id, enabled: nextEnabled)
        if let cfg = cfg {
            applyConfig(cfg)
            onConfigUpdated(cfg)
            statusLabel.stringValue = "已\(nextEnabled ? "启用" : "停用")词库「\(pack.name)」（热加载生效）"
        } else if let err = err {
            statusLabel.stringValue = "切换失败：\(err)"
        }
    }

    @objc private func handleDeletePack(_ sender: NSButton) {
        let idx = sender.tag
        guard idx >= 0 && idx < currentConfig.dictionaries.count else { return }
        let pack = currentConfig.dictionaries[idx]
        let alert = NSAlert()
        alert.messageText = "删除词库「\(pack.name)」？"
        alert.informativeText = "将从配置移除并删除本地编译词库包（\(pack.file)）。"
        alert.addButton(withTitle: "删除")
        alert.addButton(withTitle: "取消")
        guard alert.runModal() == .alertFirstButtonReturn else { return }

        let (cfg, err) = bridge.removeDict(id: pack.id)
        if let cfg = cfg {
            applyConfig(cfg)
            onConfigUpdated(cfg)
            statusLabel.stringValue = "已删除词库「\(pack.name)」"
        } else if let err = err {
            statusLabel.stringValue = "删除失败：\(err)"
        }
    }

    @objc private func handleExportTemplates() {
        let (path, err) = bridge.exportTemplates()
        if let path = path {
            let url = URL(fileURLWithPath: path, isDirectory: true)
            NSWorkspace.shared.open(url)
            statusLabel.stringValue = "已导出 3 种词库模板 + 使用说明至：\(path)"
        } else if let err = err {
            statusLabel.stringValue = "导出模板失败：\(err)"
        }
    }

    @objc private func handleOpenDictsDir() {
        guard !currentConfig.dictsDir.isEmpty else { return }
        let url = URL(fileURLWithPath: currentConfig.dictsDir, isDirectory: true)
        try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        NSWorkspace.shared.open(url)
    }
}

final class FlippedClipView: NSView {
    override var isFlipped: Bool { true }
}

// MARK: - App Delegate

final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private static let floatingBarPrefKey = "LutraFloatingBarVisible"

    private let bridge: LutraBridge
    private let initialFloatingBarOverride: Bool?
    private var editorWindow: NSWindow!
    private var textView: LutraTextView!
    private var popupPanel: NSPanel!
    private var candidateView: CandidateView!
    private var statusPanel: NSPanel!
    private var statusView: StatusBarView!
    private var menuBarItem: NSStatusItem!
    private var menuToggleModeItem: NSMenuItem!
    private var menuFloatingBarItem: NSMenuItem!
    private var settingsController: SettingsWindowController?

    private var floatingBarVisible = false
    private var currentState = EngineState()
    private var currentConfig = AppConfig()

    init(bridge: LutraBridge, initialFloatingBarOverride: Bool?) {
        self.bridge = bridge
        self.initialFloatingBarOverride = initialFloatingBarOverride
        super.init()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        floatingBarVisible = initialFloatingBarOverride
            ?? (UserDefaults.standard.object(forKey: Self.floatingBarPrefKey) as? Bool ?? false)
        if let cfg = bridge.getConfig().0 {
            currentConfig = cfg
        }
        setupCandidatePopup()
        setupStatusBar()
        setupMenuBarItem()
        setupEditorWindow()
        applyConfigToApp(currentConfig)
        editorWindow.makeKeyAndOrderFront(nil)
        editorWindow.makeFirstResponder(textView)
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationWillTerminate(_ notification: Notification) {
        bridge.stop()
    }

    func windowDidMove(_ notification: Notification) {
        repositionPopupIfVisible()
    }

    func windowDidResize(_ notification: Notification) {
        repositionPopupIfVisible()
    }

    private func setupEditorWindow() {
        let w: CGFloat = 620
        let h: CGFloat = 340
        editorWindow = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: w, height: h),
            styleMask: [.titled, .closable, .miniaturizable, .resizable],
            backing: .buffered,
            defer: false
        )
        editorWindow.title = "小水獭输入法 Lutra · macOS 预览窗（离线词库 \(bridge.dictEntryCount) 条）"
        editorWindow.backgroundColor = Theme.editorBg
        editorWindow.delegate = self
        editorWindow.center()

        let content = NSView(frame: NSRect(x: 0, y: 0, width: w, height: h))
        content.wantsLayer = true
        content.layer?.backgroundColor = Theme.editorBg.cgColor
        content.autoresizingMask = [.width, .height]
        editorWindow.contentView = content

        // Hint bar + Settings shortcut button at bottom
        let hint = NSTextField(labelWithString: "↓ 展开 · ↑ 收起 · Tab 展开 · 空格/1-5 上屏 · Esc 取消")
        hint.font = NSFont.systemFont(ofSize: 12)
        hint.textColor = Theme.editorHint
        hint.alignment = .left
        hint.frame = NSRect(x: 20, y: 12, width: w - 120, height: 20)
        hint.autoresizingMask = [.width, .maxYMargin]
        content.addSubview(hint)

        let openSettingsBtn = NSButton(title: "设置…", target: self, action: #selector(menuOpenSettings))
        openSettingsBtn.bezelStyle = .rounded
        openSettingsBtn.frame = NSRect(x: w - 92, y: 9, width: 74, height: 24)
        openSettingsBtn.autoresizingMask = [.minXMargin, .maxYMargin]
        content.addSubview(openSettingsBtn)

        // Editor container
        let scrollFrame = NSRect(x: 18, y: 42, width: w - 36, height: h - 60)
        let scroll = NSScrollView(frame: scrollFrame)
        scroll.autoresizingMask = [.width, .height]
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = true
        scroll.backgroundColor = Theme.editorSurface
        scroll.wantsLayer = true
        scroll.layer?.cornerRadius = 12
        scroll.layer?.borderWidth = 1
        scroll.layer?.borderColor = Theme.cardBorder.cgColor

        textView = LutraTextView(frame: NSRect(x: 0, y: 0, width: scrollFrame.width, height: scrollFrame.height))
        textView.backgroundColor = Theme.editorSurface
        textView.textColor = Theme.textNormal
        textView.insertionPointColor = Theme.accentTop
        textView.font = NSFont.systemFont(ofSize: 20, weight: .regular)
        textView.textContainerInset = NSSize(width: 16, height: 16)
        textView.isRichText = false
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.isAutomaticTextReplacementEnabled = false
        textView.autoresizingMask = [.width]
        textView.onKey = { [weak self] event in
            self?.handleKeyEvent(event) ?? false
        }
        textView.onToggleHotkey = { [weak self] in
            guard let self = self else { return }
            self.applyState(self.bridge.shiftTap())
        }

        scroll.documentView = textView
        content.addSubview(scroll)
    }

    private func setupCandidatePopup() {
        candidateView = CandidateView(frame: NSRect(x: 0, y: 0, width: 240, height: 70))
        candidateView.otterImage = bridge.otterImage
        candidateView.onAction = { [weak self] action in
            guard let self = self else { return }
            let st: EngineState
            switch action {
            case .toggleMode: st = self.bridge.toggleMode()
            case .toggleExpand: st = self.bridge.toggleExpand()
            case .prevPage: st = self.bridge.prevPage()
            case .nextPage: st = self.bridge.nextPage()
            case .selectCandidate(let idx): st = self.bridge.selectCandidate(idx)
            }
            self.applyState(st)
        }

        popupPanel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 240, height: 70),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        popupPanel.isOpaque = false
        popupPanel.backgroundColor = .clear
        popupPanel.hasShadow = true
        popupPanel.level = .floating
        popupPanel.hidesOnDeactivate = false
        popupPanel.contentView = candidateView
        popupPanel.orderOut(nil)
    }

    private func setupStatusBar() {
        let w: CGFloat = 192
        let h: CGFloat = 38
        statusView = StatusBarView(frame: NSRect(x: 0, y: 0, width: w, height: h))
        statusView.otterImage = bridge.otterImage
        statusView.onToggleMode = { [weak self] in
            guard let self = self else { return }
            self.applyState(self.bridge.toggleMode())
        }
        statusView.onMinimize = { [weak self] in
            self?.setFloatingBarVisible(false)
        }
        statusView.onOpenSettings = { [weak self] in
            self?.menuOpenSettings()
        }
        statusView.onQuit = {
            NSApp.terminate(nil)
        }

        statusPanel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: w, height: h),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        statusPanel.isOpaque = false
        statusPanel.backgroundColor = .clear
        statusPanel.hasShadow = true
        statusPanel.level = .floating
        statusPanel.hidesOnDeactivate = false
        statusPanel.contentView = statusView

        if let screen = NSScreen.main?.visibleFrame {
            statusPanel.setFrameOrigin(NSPoint(x: screen.maxX - w - 24, y: screen.minY + 24))
        }
        if floatingBarVisible {
            statusPanel.orderFront(nil)
        } else {
            statusPanel.orderOut(nil)
        }
    }

    private func setupMenuBarItem() {
        menuBarItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let button = menuBarItem.button {
            if let img = bridge.otterImage?.copy() as? NSImage {
                img.size = NSSize(width: 18, height: 18)
                img.isTemplate = false
                button.image = img
                button.imagePosition = .imageLeft
            }
            button.font = NSFont.systemFont(ofSize: 12, weight: .semibold)
        }

        let menu = NSMenu()
        menuToggleModeItem = NSMenuItem(
            title: "切换为英文 (En)",
            action: #selector(menuToggleMode),
            keyEquivalent: ""
        )
        menuToggleModeItem.target = self
        menu.addItem(menuToggleModeItem)

        menuFloatingBarItem = NSMenuItem(
            title: "显示悬浮状态条",
            action: #selector(menuToggleFloatingBar),
            keyEquivalent: ""
        )
        menuFloatingBarItem.target = self
        menu.addItem(menuFloatingBarItem)

        let showWindowItem = NSMenuItem(
            title: "显示预览窗",
            action: #selector(menuShowEditorWindow),
            keyEquivalent: ""
        )
        showWindowItem.target = self
        menu.addItem(showWindowItem)

        let settingsItem = NSMenuItem(
            title: "设置（词库 / 快捷键）…",
            action: #selector(menuOpenSettings),
            keyEquivalent: ","
        )
        settingsItem.target = self
        menu.addItem(settingsItem)

        menu.addItem(NSMenuItem.separator())

        let quitItem = NSMenuItem(
            title: "退出小水獭",
            action: #selector(menuQuit),
            keyEquivalent: "q"
        )
        quitItem.target = self
        menu.addItem(quitItem)

        menuBarItem.menu = menu
        refreshMenuBarItem()
    }

    private func refreshMenuBarItem() {
        let cn = currentState.chineseMode
        if let button = menuBarItem?.button {
            button.title = cn ? " 中" : " En"
            button.toolTip = cn ? "小水獭输入法 · 中文模式" : "小水獭输入法 · 英文模式"
        }
        menuToggleModeItem?.title = cn ? "切换为英文 (En)" : "切换为中文 (中)"
        menuFloatingBarItem?.state = floatingBarVisible ? .on : .off
    }

    private func setFloatingBarVisible(_ visible: Bool) {
        floatingBarVisible = visible
        UserDefaults.standard.set(visible, forKey: Self.floatingBarPrefKey)
        if visible {
            statusPanel.orderFront(nil)
        } else {
            statusPanel.orderOut(nil)
        }
        refreshMenuBarItem()
    }

    @objc private func menuToggleMode() {
        applyState(bridge.toggleMode())
    }

    @objc private func menuToggleFloatingBar() {
        setFloatingBarVisible(!floatingBarVisible)
    }

    private func applyConfigToApp(_ cfg: AppConfig) {
        currentConfig = cfg
        textView?.toggleHotkeyMode = cfg.toggleHotkey
        let overlayNote = cfg.activeOverlays > 0 ? " + \(cfg.activeOverlays) 扩展词库" : ""
        editorWindow?.title = "小水獭输入法 Lutra · macOS 预览窗（离线词库 \(cfg.totalEntries) 条\(overlayNote)）"
    }

    @objc private func menuOpenSettings() {
        if let fresh = bridge.getConfig().0 {
            applyConfigToApp(fresh)
        }
        if settingsController == nil {
            settingsController = SettingsWindowController(bridge: bridge) { [weak self] updated in
                self?.applyConfigToApp(updated)
            }
        }
        settingsController?.show(config: currentConfig)
    }

    @objc private func menuShowEditorWindow() {
        editorWindow.makeKeyAndOrderFront(nil)
        editorWindow.makeFirstResponder(textView)
        NSApp.activate(ignoringOtherApps: true)
    }

    @objc private func menuQuit() {
        NSApp.terminate(nil)
    }

    private func handleKeyEvent(_ event: NSEvent) -> Bool {
        let mods = event.modifierFlags
        let shift = mods.contains(.shift)
        let capsLock = mods.contains(.capsLock)
        let ctrl = mods.contains(.control)
        let alt = mods.contains(.option)
        let cmd = mods.contains(.command)
        if cmd || ctrl || alt {
            return false
        }

        // In English mode, insert printable ASCII directly inside Lutra so
        // macOS never routes keystrokes to another active input method (e.g. WeType / Pinyin).
        if !currentState.chineseMode {
            return insertPrintableASCII(event)
        }

        let keyCode = event.keyCode
        let vk: UInt16
        var ascii: UInt8 = 0

        switch keyCode {
        case 51: vk = 0x08 // Backspace
        case 48: vk = 0x09 // Tab
        case 36, 76: vk = 0x0D // Return / Enter
        case 53: vk = 0x1B // Escape
        case 49: vk = 0x20; ascii = 0x20 // Space
        case 116: vk = 0x21 // PageUp
        case 121: vk = 0x22 // PageDown
        case 123: vk = 0x25 // Left
        case 126: vk = 0x26 // Up
        case 124: vk = 0x27 // Right
        case 125: vk = 0x28 // Down
        case 27:
            vk = 0xBD
            ascii = event.characters?.first?.asciiValue ?? UInt8(ascii: "-") // Minus / Underscore
        case 24:
            vk = 0xBB
            ascii = event.characters?.first?.asciiValue ?? UInt8(ascii: "=") // Equal / Plus
        default:
            vk = 0
            if let ch = event.characters?.first, let val = ch.asciiValue {
                ascii = val
            } else if let ch = event.charactersIgnoringModifiers?.first, let val = ch.asciiValue {
                ascii = val
            } else {
                return insertPrintableASCII(event)
            }
        }

        let st = bridge.sendKey(vk: vk, ascii: ascii, shift: shift || capsLock, ctrl: ctrl, alt: alt)
        if st.handled {
            applyState(st)
            return true
        }

        // Unhandled key outside composition breaks consecutive Chinese phrase pairing.
        if currentState.preedit.isEmpty {
            bridge.breakPhrase()
        }

        // Keep unhandled printable ASCII (e.g. Shift+letter, Caps Lock, digits, punctuation)
        // inside Lutra instead of falling through to the OS input method.
        return insertPrintableASCII(event)
    }

    private func insertPrintableASCII(_ event: NSEvent) -> Bool {
        guard let chars = event.characters, !chars.isEmpty else {
            return false
        }
        guard chars.unicodeScalars.allSatisfy({ $0.value >= 0x20 && $0.value <= 0x7E }) else {
            return false
        }
        textView.insertText(chars, replacementRange: textView.selectedRange())
        return true
    }

    private func applyState(_ st: EngineState) {
        currentState = st
        statusView.chineseMode = st.chineseMode
        statusView.needsDisplay = true
        refreshMenuBarItem()

        if !st.commit.isEmpty {
            textView.insertText(st.commit, replacementRange: textView.selectedRange())
        }

        let visible = !st.preedit.isEmpty && !st.candidates.isEmpty
        if !visible {
            popupPanel.orderOut(nil)
            return
        }

        candidateView.state = st
        let sz = candidateView.measureCardSize()
        candidateView.frame = NSRect(origin: .zero, size: sz)
        let caret = textView.caretScreenRect()
        var originX = caret.minX
        var originY = caret.minY - sz.height - 8

        if let screen = (editorWindow.screen ?? NSScreen.main)?.visibleFrame {
            if originX + sz.width > screen.maxX - 8 {
                originX = max(screen.minX + 8, screen.maxX - sz.width - 8)
            }
            if originY < screen.minY + 8 {
                originY = caret.maxY + 8
            }
        }
        popupPanel.setFrame(NSRect(x: originX, y: originY, width: sz.width, height: sz.height), display: true)
        popupPanel.orderFront(nil)
        candidateView.needsDisplay = true
    }

    private func repositionPopupIfVisible() {
        guard let panel = popupPanel, panel.isVisible else { return }
        applyState(currentState)
    }
}

// MARK: - Entry Point

let rootDir = FileManager.default.currentDirectoryPath
let rawArgs = Array(CommandLine.arguments.dropFirst())
let positionalArgs = rawArgs.filter { !$0.hasPrefix("--") }
let floatingBarOverride: Bool? = rawArgs.contains("--float-bar")
    ? true
    : (rawArgs.contains("--tray") || rawArgs.contains("--minimized") ? false : nil)

let daemonPath = positionalArgs.count >= 1
    ? positionalArgs[0]
    : "\(rootDir)/target/debug/lutra-daemon"
let dictPath = positionalArgs.count >= 2
    ? positionalArgs[1]
    : "\(rootDir)/data/lutra.ltrd"

let bridge = LutraBridge(daemonPath: daemonPath, dictPath: dictPath)
guard bridge.start() else {
    fputs("Could not start lutra-daemon --stdio at \(daemonPath)\n", stderr)
    exit(1)
}

let app = NSApplication.shared
let delegate = AppDelegate(bridge: bridge, initialFloatingBarOverride: floatingBarOverride)
app.delegate = delegate
app.run()
