import AppKit
import SwiftUI

@MainActor
enum Motion {
    static var reducedOverride: Bool?

    static var reduced: Bool {
        reducedOverride ?? NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
    }

    static var structural: Animation? {
        unlessReduced(.smooth(duration: 0.22))
    }

    static var reorder: Animation? {
        unlessReduced(.snappy(duration: 0.3))
    }

    static var confirm: Animation? {
        unlessReduced(.snappy(duration: 0.2))
    }

    private static func unlessReduced(_ animation: Animation) -> Animation? {
        reduced ? nil : animation
    }
}

extension View {
    func motion<Value: Equatable>(_ animation: Animation?, value: Value) -> some View {
        transaction(value: value) { transaction in
            guard let animation else { return }
            transaction.disablesAnimations = false
            transaction.animation = animation
        }
    }
}
