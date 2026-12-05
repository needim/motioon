// The scenario uses the same AppKit accessibility service as a screen reader.
import ApplicationServices
import Foundation

let arguments = CommandLine.arguments
let app = AXUIElementCreateApplication(Int32(arguments[1])!)

func read(_ element: AXUIElement, _ attribute: String) -> CFTypeRef? {
    var value: CFTypeRef?
    let result = AXUIElementCopyAttributeValue(element, attribute as CFString, &value)
    return result == .success ? value : nil
}

func find(_ element: AXUIElement, label: String, depth: Int = 0) -> AXUIElement? {
    if [read(element, "AXDescription"), read(element, "AXTitle"), read(element, "AXLabel")].contains(where: { $0 as? String == label }),
       read(element, "AXRole") as? String != "AXGroup" { return element }
    guard depth < 40 else { return nil }
    let children = read(element, depth == 0 ? "AXWindows" : "AXChildren") as? [AXUIElement] ?? []
    return children.lazy.compactMap { find($0, label: label, depth: depth + 1) }.first
}

let label = arguments[2]
guard let element = find(app, label: label) else {
    FileHandle.standardError.write(Data("Accessibility element not found: \(label); trusted: \(AXIsProcessTrusted()); windows: \((read(app, "AXWindows") as? [AXUIElement])?.count ?? -1)\n".utf8))
    exit(2)
}
let operation = arguments[3]
if operation == "selected" {
    // A tab is a radio button on macOS: chosen when its value is 1.
    let radio = read(element, "AXRole") as? String == "AXRadioButton"
    let key = radio ? "AXValue" : "AXSelected"
    print((read(element, key) as? NSNumber)?.boolValue ?? false)
} else if operation == "get" {
    if let value = read(element, "AXValue") { print(value) }
} else {
    let result: AXError
    if operation == "set" {
        let value = arguments[4]
        let raw: CFTypeRef = read(element, "AXRole") as? String == "AXSlider"
            ? NSNumber(value: Double(value)!) : value as CFString
        result = AXUIElementSetAttributeValue(element, "AXValue" as CFString, raw)
    } else {
        result = AXUIElementPerformAction(element, operation as CFString)
    }
    guard result == .success else {
        FileHandle.standardError.write(Data("\(label): \(operation) failed (\(result.rawValue))\n".utf8))
        exit(3)
    }
}
