#!/usr/bin/env swift
// Generates Retina-ready macOS DMG installer backgrounds. The design sits in the top-left 660x400; the image is larger and plain
// beyond it, so no bare area shows when the window is taller (Finder's path and status bars are the user's setting) or resized.
//   build/dmg-background.png     (1320x900, 1x logical points)
//   build/dmg-background@2x.png  (2640x1800, 2x Retina pixels)
//   build/dmg-installer-background.png, @2x  (the disk image that holds Install Arctri: one icon, no arrow)
// Usage: swift scripts/make-dmg-bg.swift [--theme dark|light]

import AppKit
import CoreGraphics
import Foundation

struct Palette {
    let isDark: Bool
    let bgTop: NSColor
    let bgBottom: NSColor
    let glowColor: NSColor
    let dotColor: NSColor
    let cardFill: NSColor
    let cardBorder: NSColor
    let cardShadow: NSColor
    let titleColor: NSColor
    let subtitleColor: NSColor
    let arrowPillFill: NSColor
    let arrowPillBorder: NSColor
    let arrowStroke: NSColor
    let guideLine: NSColor
}

let darkPalette = Palette(
    isDark: true,
    bgTop: NSColor(srgbRed: 0.055, green: 0.055, blue: 0.065, alpha: 1),
    bgBottom: NSColor(srgbRed: 0.095, green: 0.095, blue: 0.112, alpha: 1),
    glowColor: NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.055),
    dotColor: NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.045),
    cardFill: NSColor(srgbRed: 0.115, green: 0.115, blue: 0.132, alpha: 0.92),
    cardBorder: NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.10),
    cardShadow: NSColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.45),
    titleColor: NSColor(srgbRed: 0.95, green: 0.95, blue: 0.97, alpha: 1),
    subtitleColor: NSColor(srgbRed: 0.58, green: 0.58, blue: 0.64, alpha: 1),
    arrowPillFill: NSColor(srgbRed: 0.145, green: 0.145, blue: 0.168, alpha: 0.96),
    arrowPillBorder: NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.14),
    arrowStroke: NSColor(srgbRed: 0.90, green: 0.90, blue: 0.94, alpha: 1),
    guideLine: NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.16)
)

let lightPalette = Palette(
    isDark: false,
    bgTop: NSColor(srgbRed: 0.978, green: 0.978, blue: 0.984, alpha: 1),
    bgBottom: NSColor(srgbRed: 0.925, green: 0.927, blue: 0.940, alpha: 1),
    glowColor: NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.90),
    dotColor: NSColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.048),
    cardFill: NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.90),
    cardBorder: NSColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.085),
    cardShadow: NSColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.09),
    titleColor: NSColor(srgbRed: 0.08, green: 0.08, blue: 0.10, alpha: 1),
    subtitleColor: NSColor(srgbRed: 0.42, green: 0.42, blue: 0.46, alpha: 1),
    arrowPillFill: NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.96),
    arrowPillBorder: NSColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.10),
    arrowStroke: NSColor(srgbRed: 0.15, green: 0.15, blue: 0.18, alpha: 1),
    guideLine: NSColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.15)
)

func renderBackground(scale: CGFloat, palette p: Palette, installer: Bool = false, outPath: String) throws {
    let w: CGFloat = 660
    let h: CGFloat = 400
    let canvasW: CGFloat = 1320
    let canvasH: CGFloat = 900
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil,
        pixelsWide: Int(canvasW * scale),
        pixelsHigh: Int(canvasH * scale),
        bitsPerSample: 8,
        samplesPerPixel: 4,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: .deviceRGB,
        bytesPerRow: 0,
        bitsPerPixel: 0
    )!
    rep.size = NSSize(width: canvasW, height: canvasH)

    let ctx = NSGraphicsContext(bitmapImageRep: rep)!.cgContext
    ctx.translateBy(x: 0, y: canvasH)
    ctx.scaleBy(x: 1, y: -1)

    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: true)

    let cs = CGColorSpaceCreateDeviceRGB()

    ctx.setFillColor(p.bgBottom.cgColor)
    ctx.fill(CGRect(x: 0, y: 0, width: canvasW, height: canvasH))

    // Base vertical gradient
    let grad = CGGradient(colorsSpace: cs, colors: [p.bgTop.cgColor, p.bgBottom.cgColor] as CFArray, locations: [0, 1])!
    ctx.drawLinearGradient(grad, start: CGPoint(x: w / 2, y: 0), end: CGPoint(x: w / 2, y: h), options: [])

    // Subtle top ambient radial glow
    let glow = CGGradient(colorsSpace: cs, colors: [p.glowColor.cgColor, p.glowColor.withAlphaComponent(0).cgColor] as CFArray, locations: [0, 1])!
    ctx.drawRadialGradient(glow, startCenter: CGPoint(x: w / 2, y: 0), startRadius: 0, endCenter: CGPoint(x: w / 2, y: 0), endRadius: 340, options: [])

    // Fine architectural dot grid (fades smoothly into solid bottom color over the bottom 50px for a seamless canvas edge)
    let step: CGFloat = 20
    var gy: CGFloat = 16
    while gy < h - 10 {
        let fade = min(1.0, max(0.0, (h - 14 - gy) / 48.0))
        if fade > 0.01 {
            ctx.setFillColor(p.dotColor.withAlphaComponent(p.dotColor.alphaComponent * fade).cgColor)
            var gx: CGFloat = 16
            while gx < canvasW - 10 {
                ctx.fillEllipse(in: CGRect(x: gx - 0.75, y: gy - 0.75, width: 1.5, height: 1.5))
                gx += step
            }
        }
        gy += step
    }

    // Header: Title + Subtitle
    let titleStr = NSAttributedString(string: installer ? "Install Arctri" : "Arctri", attributes: [
        .font: NSFont.systemFont(ofSize: 22, weight: .semibold),
        .foregroundColor: p.titleColor,
        .kern: -0.4
    ])
    let titleSize = titleStr.size()
    titleStr.draw(at: CGPoint(x: (w - titleSize.width) / 2, y: 34))

    let subStr = NSAttributedString(string: installer ? "Double-click to install" : "Drag Arctri to Applications to install", attributes: [
        .font: NSFont.systemFont(ofSize: 12.5, weight: .regular),
        .foregroundColor: p.subtitleColor
    ])
    let subSize = subStr.size()
    subStr.draw(at: CGPoint(x: (w - subSize.width) / 2, y: 66))

    // Two icon bays aligned with electron-builder.yml contents (x=185 and x=475, y=206)
    let bayCenters: [CGPoint] = installer ? [CGPoint(x: 330, y: 224)] : [CGPoint(x: 185, y: 224), CGPoint(x: 475, y: 224)]
    let bayW: CGFloat = 166
    let bayH: CGFloat = 180
    let bayR: CGFloat = 24

    for (idx, c) in bayCenters.enumerated() {
        let rect = CGRect(x: c.x - bayW / 2, y: c.y - bayH / 2, width: bayW, height: bayH)
        let path = CGPath(roundedRect: rect, cornerWidth: bayR, cornerHeight: bayR, transform: nil)
        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 0, height: -6), blur: 20, color: p.cardShadow.cgColor)
        ctx.addPath(path)
        ctx.setFillColor(p.cardFill.cgColor)
        ctx.fillPath()
        ctx.restoreGState()

        ctx.saveGState()
        ctx.addPath(path)
        if idx == 1 {
            ctx.setLineDash(phase: 0, lengths: [5, 4])
            ctx.setStrokeColor(p.cardBorder.withAlphaComponent(p.isDark ? 0.22 : 0.18).cgColor)
        } else {
            ctx.setStrokeColor(p.cardBorder.cgColor)
        }
        ctx.setLineWidth(1.2)
        ctx.strokePath()
        ctx.restoreGState()
    }

    if !installer {
        // Dashed connecting track + centered arrow pill
        let arrowY: CGFloat = 210
        ctx.saveGState()
        ctx.setStrokeColor(p.guideLine.cgColor)
        ctx.setLineWidth(1.5)
        ctx.setLineDash(phase: 0, lengths: [3, 4])
        ctx.move(to: CGPoint(x: 185 + bayW / 2 + 10, y: arrowY))
        ctx.addLine(to: CGPoint(x: 330 - 23, y: arrowY))
        ctx.move(to: CGPoint(x: 330 + 23, y: arrowY))
        ctx.addLine(to: CGPoint(x: 475 - bayW / 2 - 10, y: arrowY))
        ctx.strokePath()
        ctx.restoreGState()

        let pillR: CGFloat = 19
        let pillRect = CGRect(x: 330 - pillR, y: arrowY - pillR, width: pillR * 2, height: pillR * 2)
        ctx.saveGState()
        ctx.setShadow(offset: CGSize(width: 0, height: -3), blur: 10, color: p.cardShadow.cgColor)
        ctx.setFillColor(p.arrowPillFill.cgColor)
        ctx.fillEllipse(in: pillRect)
        ctx.restoreGState()

        ctx.setStrokeColor(p.arrowPillBorder.cgColor)
        ctx.setLineWidth(1.0)
        ctx.strokeEllipse(in: pillRect)

        // Vector arrow
        ctx.saveGState()
        ctx.setStrokeColor(p.arrowStroke.cgColor)
        ctx.setLineWidth(2.0)
        ctx.setLineCap(.round)
        ctx.setLineJoin(.round)
        ctx.move(to: CGPoint(x: 330 - 6.5, y: arrowY))
        ctx.addLine(to: CGPoint(x: 330 + 6.5, y: arrowY))
        ctx.move(to: CGPoint(x: 330 + 1.5, y: arrowY - 5))
        ctx.addLine(to: CGPoint(x: 330 + 6.5, y: arrowY))
        ctx.addLine(to: CGPoint(x: 330 + 1.5, y: arrowY + 5))
        ctx.strokePath()
        ctx.restoreGState()
    }

    NSGraphicsContext.restoreGraphicsState()

    guard let png = rep.representation(using: .png, properties: [:]) else {
        throw NSError(domain: "make-dmg-bg", code: 1, userInfo: [NSLocalizedDescriptionKey: "Failed to encode PNG"])
    }
    try png.write(to: URL(fileURLWithPath: outPath))
}

let args = CommandLine.arguments
var theme = "dark"
if let idx = args.firstIndex(of: "--theme"), idx + 1 < args.count {
    theme = args[idx + 1].lowercased()
}
let palette = theme == "light" ? lightPalette : darkPalette

try renderBackground(scale: 1.0, palette: palette, outPath: "build/dmg-background.png")
try renderBackground(scale: 2.0, palette: palette, outPath: "build/dmg-background@2x.png")
try renderBackground(scale: 1.0, palette: palette, installer: true, outPath: "build/dmg-installer-background.png")
try renderBackground(scale: 2.0, palette: palette, installer: true, outPath: "build/dmg-installer-background@2x.png")
print("DMG backgrounds written (theme: \(theme)): build/dmg-background.png (1320x900), build/dmg-background@2x.png (2640x1800)")
