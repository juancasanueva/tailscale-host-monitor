// Draws the Tailscale Host Monitor app icon as a 1024×1024 PNG.
//
// Same geometry as the About view's `app_icon` (crates/thm-app/src/views/about.rs):
// a 64-unit dark rounded tile with an accent border, a blue pulse line, and a
// green status dot. Only CoreGraphics and ImageIO are used (no AppKit).
//
// Usage: swift scripts/make-icon.swift <output.png>

import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

func rgb(_ hex: UInt32, _ alpha: CGFloat = 1) -> CGColor {
    CGColor(
        srgbRed: CGFloat((hex >> 16) & 0xff) / 255,
        green: CGFloat((hex >> 8) & 0xff) / 255,
        blue: CGFloat(hex & 0xff) / 255,
        alpha: alpha
    )
}

guard CommandLine.arguments.count == 2 else {
    FileHandle.standardError.write("usage: make-icon.swift <output.png>\n".data(using: .utf8)!)
    exit(2)
}
let output = URL(fileURLWithPath: CommandLine.arguments[1])

let canvas = 1024
// macOS icon grid: an 824 pt tile centred on the 1024 pt canvas.
let tile: CGFloat = 824
let inset = (CGFloat(canvas) - tile) / 2
let s = tile / 64  // About-view units → pixels

guard
    let space = CGColorSpace(name: CGColorSpace.sRGB),
    let ctx = CGContext(
        data: nil, width: canvas, height: canvas, bitsPerComponent: 8, bytesPerRow: 0,
        space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
else {
    FileHandle.standardError.write("could not create a bitmap context\n".data(using: .utf8)!)
    exit(1)
}

// Top-left origin so the About-view coordinates apply unchanged.
ctx.translateBy(x: 0, y: CGFloat(canvas))
ctx.scaleBy(x: 1, y: -1)
ctx.setShouldAntialias(true)
func at(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: inset + x * s, y: inset + y * s) }

// Soft drop shadow under the tile, as macOS icons have.
let tileRect = CGRect(x: inset, y: inset, width: tile, height: tile)
let tilePath = CGPath(roundedRect: tileRect, cornerWidth: 14 * s, cornerHeight: 14 * s, transform: nil)
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: 10), blur: 28, color: rgb(0x000000, 0.45))
ctx.addPath(tilePath)
ctx.setFillColor(rgb(0x182235))
ctx.fillPath()
ctx.restoreGState()

// Border (2 units, drawn inside the tile edge).
let border = 2 * s
let borderPath = CGPath(
    roundedRect: tileRect.insetBy(dx: border / 2, dy: border / 2),
    cornerWidth: 14 * s - border / 2, cornerHeight: 14 * s - border / 2, transform: nil)
ctx.addPath(borderPath)
ctx.setStrokeColor(rgb(0x36578d))
ctx.setLineWidth(border)
ctx.strokePath()

// Pulse line.
let points: [(CGFloat, CGFloat)] = [(10, 38), (20, 38), (25, 24), (32, 46), (38, 30), (42, 38), (54, 38)]
ctx.beginPath()
ctx.move(to: at(points[0].0, points[0].1))
for (x, y) in points.dropFirst() { ctx.addLine(to: at(x, y)) }
ctx.setStrokeColor(rgb(0x7cb4ff))
ctx.setLineWidth(3.5 * s)
ctx.setLineJoin(.round)
ctx.setLineCap(.round)
ctx.strokePath()

// Status dot.
let r = 4 * s
let centre = at(54, 38)
ctx.setFillColor(rgb(0x5dd39e))
ctx.fillEllipse(in: CGRect(x: centre.x - r, y: centre.y - r, width: 2 * r, height: 2 * r))

guard
    let image = ctx.makeImage(),
    let dest = CGImageDestinationCreateWithURL(output as CFURL, UTType.png.identifier as CFString, 1, nil)
else {
    FileHandle.standardError.write("could not create \(output.path)\n".data(using: .utf8)!)
    exit(1)
}
CGImageDestinationAddImage(dest, image, nil)
guard CGImageDestinationFinalize(dest) else {
    FileHandle.standardError.write("could not write \(output.path)\n".data(using: .utf8)!)
    exit(1)
}
