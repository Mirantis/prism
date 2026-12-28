import AppKit
import PrismGeneratedUI
import PrismText
import PrismTranscript
import PrismUI

// PrismBench scroll [messages] [charts]    measures layout and scrolling, and fails over the limit
// PrismBench picture <file> [theme] [open] saves a picture of a sample conversation
//
// The window is transparent and the process has no Dock icon, so a run never shows on the screen.

@MainActor
final class Bench: NSObject, NSApplicationDelegate {
    let arguments = Array(CommandLine.arguments.dropFirst())
    let view = TranscriptView()
    var frames: [Double] = []
    var link: CADisplayLink?
    var last = 0.0
    var missed = 0
    var busy: [Double] = []
    var step = 0

    lazy var window: NSWindow = {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 900, height: 1000), styleMask: [.borderless], backing: .buffered, defer: false)
        window.alphaValue = 0
        window.ignoresMouseEvents = true
        window.contentView = view
        return window
    }()

    func applicationDidFinishLaunching(_ notification: Notification) {
        window.orderFrontRegardless()
        if arguments.first == "picture" { picture() } else { scroll() }
    }

    func picture() {
        let slug = arguments.count > 2 ? arguments[2] : "dark"
        let catalog = ThemeCatalog()
        view.theme = catalog.theme(slug, light: catalog.themes.first { $0.slug == slug }?.isLight ?? false)
        view.show([TranscriptRow(id: "day", kind: .day("Today"))] + Samples.conversation(6, open: arguments.contains("open"))
            + [TranscriptRow(id: "n", kind: .note("Conversation compacted — 12 older messages summarized.", isError: false))])
        window.setContentSize(NSSize(width: 900, height: view.contentHeight))
        view.layoutSubtreeIfNeeded()
        let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(view.bounds.width) * 2, pixelsHigh: Int(view.bounds.height) * 2, bitsPerSample: 8,
                                      samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
        bitmap.size = view.bounds.size
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
        view.theme.background.nsColor.setFill()
        view.bounds.fill()
        view.cacheDisplay(in: view.bounds, to: bitmap)
        try! bitmap.representation(using: .png, properties: [:])!.write(to: URL(filePath: arguments[1]))
        exit(0)
    }

    func scroll() {
        let count = arguments.count > 1 ? Int(arguments[1])! : 1000
        let rows = arguments.contains("charts") ? Samples.charts(count) : Samples.conversation(count)
        view.handlers.makeSlot = { slot in
            guard case .chart(let chart) = slot.content else { return nil }
            return ChartBox(chart) { .dark }
        }
        let clock = ContinuousClock()
        print("layout and first draw of \(count) messages:", clock.measure {
            view.show(rows)
            window.displayIfNeeded()
        })
        view.contentView.scroll(to: .zero)
        link = view.displayLink(target: self, selector: #selector(tick))
        link?.add(to: .main, forMode: .common)
    }

    @objc func tick(_ link: CADisplayLink) {
        let start = CACurrentMediaTime()
        let cpu = clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)
        if last > 0, step > 60, link.timestamp - last > link.duration * 1.5 { missed += 1 }
        last = link.timestamp
        step += 1
        view.contentView.setBoundsOrigin(NSPoint(x: 0, y: CGFloat(step) * 90))
        view.reflectScrolledClipView(view.contentView)
        window.displayIfNeeded()
        CATransaction.flush()
        frames.append((CACurrentMediaTime() - start) * 1000)
        busy.append(Double(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) - cpu) / 1_000_000)
        guard step == 1200 else { return }
        link.invalidate()
        frames.sort()
        busy.sort()
        func at(_ list: [Double], _ share: Double) -> String { String(format: "%.2f ms", list[Int(Double(list.count - 1) * share)]) }
        print("main thread per frame: median \(at(busy, 0.5)), p99 \(at(busy, 0.99)), longest \(at(busy, 1))")
        print("with waiting for the display: median \(at(frames, 0.5)), p99 \(at(frames, 0.99))")
        print("missed frames: \(missed) of 1140 at \(Int((1 / link.duration).rounded())) Hz")
        if arguments.contains("hold") { print("pid \(getpid())"); return }
        print("memory: \(footprint() / 1_048_576) MB")
        let limit = 8.3 * (ProcessInfo.processInfo.environment["PRISM_SPEED_FACTOR"].flatMap(Double.init) ?? 1)
        exit(busy[Int(Double(busy.count - 1) * 0.99)] <= limit ? 0 : 1)
    }

    func footprint() -> Int {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
        _ = withUnsafeMutablePointer(to: &info) { pointer in
            pointer.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) }
        }
        return Int(info.phys_footprint)
    }
}

/// A chart as the app has it, without its menu.
final class ChartBox: ChartView, SlotView {
    let isReusable = true
    func show(_ content: SlotContent) -> Bool {
        guard case .chart(let next) = content else { return false }
        chart = next
        return true
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
let bench = Bench()
app.delegate = bench
app.run()
