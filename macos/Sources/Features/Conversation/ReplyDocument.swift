import AppKit
import SwiftUI
import UniformTypeIdentifiers

struct ReplyDocument: View {
    let parts: [String]

    var markdown: String { parts.joined(separator: "\n\n") }

    var body: some View {
        Menu {
            Button("Save Markdown…") { save(word: false) }
            Button("Save Word Document…") { save(word: true) }
            Divider()
            Button("Print or Save PDF…") { printOperation().run() }
        } label: {
            Image(systemName: "square.and.arrow.down")
                .icon(.control)
                .foregroundStyle(Theme.text)
                .frame(width: 26, height: 26)
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("Export answer")
        .accessibilityLabel("Export answer")
    }

    private var document: NSAttributedString {
        let output = NSMutableAttributedString()
        for part in parts {
            let string = MarkdownRenderer.rendering(MarkdownSource(text: part, size: 13, secondary: false)).string
            if output.length > 0 { output.append(NSAttributedString(string: "\n")) }
            output.append(MarkdownCopy.document(string, ranges: [NSRange(location: 0, length: string.length)]))
        }
        return output
    }

    func wordData() throws -> Data {
        let text = NSMutableAttributedString(attributedString: document)
        text.enumerateAttribute(.markdownCell, in: NSRange(location: 0, length: text.length), options: .reverse) { mark, range, _ in
            guard let cell = mark as? MarkdownCellMark, cell.column > 0, range.location > 0 else { return }
            text.replaceCharacters(in: NSRange(location: range.location - 1, length: 1), with: "\t")
        }
        return try text.data(from: NSRange(location: 0, length: text.length), documentAttributes: [.documentType: NSAttributedString.DocumentType.officeOpenXML])
    }

    private func save(word: Bool) {
        let panel = NSSavePanel()
        let ext = word ? "docx" : "md"
        panel.nameFieldStringValue = "Answer.\(ext)"
        panel.allowedContentTypes = [UTType(filenameExtension: ext) ?? .data]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let data = try word ? wordData() : Data(markdown.utf8)
            try data.write(to: url, options: .atomic)
        } catch {
            NSApp.presentError(error)
        }
    }

    func printOperation() -> NSPrintOperation {
        let info = NSPrintInfo()
        info.horizontalPagination = .fit
        info.verticalPagination = .automatic
        info.isVerticallyCentered = false
        let width = info.paperSize.width - info.leftMargin - info.rightMargin
        let view = NSTextView(usingTextLayoutManager: false)
        view.frame = NSRect(x: 0, y: 0, width: width, height: 1)
        view.isVerticallyResizable = true
        view.textStorage?.setAttributedString(document)
        view.sizeToFit()
        return NSPrintOperation(view: view, printInfo: info)
    }
}
