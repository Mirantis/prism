import Foundation
import PrismRuntime

/// Lays out the components of `show_ui` and of extension pages. Text goes through the transcript's own
/// layout; charts, images and buttons get a slot.
extension RowComposer {
    public mutating func add(_ ui: GeneratedUI, attachments: [Attachment] = [], pressable: Bool = true) {
        self.attachments = attachments
        add(ui.root, of: ui, depth: 0)
        if let pressed = ui.pressed, pressable {
            y += 8
            label("\(pressed.by?.name ?? "Someone") pressed “\(pressed.label)”", size: style.labelSize, ink: .secondary)
        }
    }

    private mutating func add(_ id: String, of ui: GeneratedUI, depth: Int) {
        guard let element = ui.elements[id] else { return }
        let slotID = "ui:\(ui.id):\(id)"
        switch element {
        case .card(let title, let children):
            box(.card, padding: CGSize(width: 16, height: 14)) { column in
                if let title {
                    column.place(column.style.plain(title, size: column.style.bodySize * 1.07, bold: true, ink: .strong))
                    column.y += 10
                }
                for (index, child) in children.enumerated() {
                    if index > 0 { column.y += 12 }
                    column.add(child, of: ui, depth: depth + 1)
                }
            }
        case .heading(let text): place(style.plain(text, size: style.bodySize * 1.07, bold: true, ink: .strong))
        case .text(let text): place(style.plain(text, size: style.bodySize))
        case .note(let text): place(style.plain(text, size: style.labelSize, ink: .secondary))
        case .divider:
            decorate(.rule, CGRect(x: left, y: y, width: width, height: 1))
            y += 1
        case .fields(let fields):
            for (index, field) in fields.enumerated() {
                if index > 0 { y += 6 }
                pair(style.plain(field.label, size: style.bodySize * 0.93, ink: .secondary),
                     style.plain(field.value, size: style.bodySize * 0.93, ink: .strong))
            }
        case .table(let columns, let rows):
            table([columns] + rows, headerInk: .secondary)
        case .comparison(let rows, let options):
            let header = [""] + options.map(\.title)
            table([header] + rows.enumerated().map { index, name in [name] + options.map { $0.values[index] } }, headerInk: .strong)
        case .checklist(let items):
            for (index, item) in items.enumerated() {
                if index > 0 { y += 6 }
                let side = style.bodySize * 1.05
                decorate(.symbol(item.done ? "checkmark.circle" : "circle", item.done ? .ok : .faint),
                         CGRect(x: left, y: y, width: side, height: side))
                inset(left: side + 8) { $0.place($0.style.plain(item.text, size: $0.style.bodySize, ink: item.done ? .secondary : .body)) }
            }
        case .chart(let chart): slot(slotID, .chart(chart), height: 240)
        case .image(let reference, let alt): addImage(reference, alt: alt, slotID: slotID)
        case .actions(let children):
            let buttons = children.compactMap { child -> SlotContent.UIButton? in
                switch ui.elements[child] {
                case .button(let label, let style): .init(element: child, label: label, style: style, url: nil)
                case .linkButton(let label, let url): .init(element: child, label: label, style: nil, url: url)
                default: nil
                }
            }
            slot(slotID, .buttons(ui: ui.id, buttons, pressed: ui.pressed?.elementId), height: 28)
        case .linkButton(let label, let url):
            slot(slotID, .buttons(ui: ui.id, [.init(element: id, label: label, style: nil, url: url)], pressed: nil), height: 28)
        case .button(let label, let style):
            slot(slotID, .buttons(ui: ui.id, [.init(element: id, label: label, style: style, url: nil)], pressed: ui.pressed?.elementId), height: 28)
        case .unknown: break
        }
    }

    private mutating func addImage(_ reference: String, alt: String, slotID: String) {
        if reference.hasPrefix("data:image/") {
            slot(slotID, .dataImage(url: reference, alt: alt), height: 200)
            return
        }
        let id = reference.replacing(/^attachment:(\/\/)?/, with: "")
        if let file = attachments.first(where: { $0.id == id }) { return addImage(file) }
        place(style.plain(alt, size: style.labelSize, ink: .secondary))
    }

    private mutating func table(_ rows: [[String]], headerInk: InkRole) {
        table(rows.enumerated().map { index, row in
            row.enumerated().map { column, cell in
                let isName = index > 0 && column == 0 && headerInk == .strong
                return style.plain(cell, size: style.bodySize * 0.93, bold: index == 0, ink: index == 0 ? headerInk : isName ? .secondary : .body)
            }
        })
    }

    /// A name on the left and its value beside it.
    mutating func pair(_ name: NSAttributedString, _ value: NSAttributedString) {
        let top = y
        let nameWidth = min(width * 0.36, 180)
        inset(left: 0, right: width - nameWidth) { $0.place(name) }
        let bottom = y
        y = top
        inset(left: nameWidth + 12) { $0.place(value, separator: "\t") }
        y = max(y, bottom)
    }
}
