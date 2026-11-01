// 把一张正方形原图加工成符合 macOS 视觉规格的 1024 图标。
//
// macOS 是唯一不替开发者裁圆角的平台（iOS / Android / watchOS 都由系统套遮罩）。
// 实测：给一个直角满版的 icns，系统渲染出来四角 alpha 仍是 1.0，方方正正地杵在
// Dock 里，和旁边的圆角图标格格不入。所以这里要自己做四步：
//   1. 裁掉原图四周的透明留白（否则留白会被一起缩进 824，图标变成小小一粒）
//   2. 内容缩到画布的 824/1024（四周各留 100px，不留就会比邻居大 24%）
//   3. 圆角半径 = 内容边长 × 0.225（Apple 网格的 185.4 / 824）
//   4. 可选投影：半径 28、Y 偏移 12、纯黑 50%，Apple 模板给的值
//
// 用法：swift scripts/mac-icon.swift <输入> <输出> [画布=1024] [占比=0.8047]
//              [--no-round] [--shadow] [--keep-margin]

import AppKit
import Foundation

func die(_ msg: String) -> Never {
    FileHandle.standardError.write((msg + "\n").data(using: .utf8)!)
    exit(1)
}

var positional: [String] = []
var rounded = true
var withShadow = false
var trim = true
for a in CommandLine.arguments.dropFirst() {
    switch a {
    case "--no-round": rounded = false
    case "--shadow": withShadow = true
    case "--keep-margin": trim = false
    default: positional.append(a)
    }
}

guard positional.count >= 2 else {
    die("用法: mac-icon <输入> <输出> [画布] [占比] [--no-round] [--shadow] [--keep-margin]")
}

let inPath = positional[0]
let outPath = positional[1]
let canvas = positional.count > 2 ? (Int(positional[2]) ?? 1024) : 1024
// 824/1024 = 0.8047 是 Apple 官方网格：1024 画布里内容占 824，四周各留 100
let ratio = positional.count > 3 ? (Double(positional[3]) ?? 0.8047) : 0.8047
// 185.4/824 = 0.225 是 Big Sur 之后的连续曲率圆角半径
let cornerRatio = 0.225

guard canvas > 0, ratio > 0, ratio <= 1 else { die("参数越界") }
guard let img = NSImage(contentsOfFile: inPath) else { die("读不到 \(inPath)") }

/// 不透明像素的归一化包围盒。**注意 y 轴从顶部算**——NSBitmapImageRep.colorAt
/// 是左上原点，而 AppKit 的绘制坐标是左下原点，换算时要把 y 翻过来。
/// 返回 (bbox, 四角平均 alpha)。
func analyze(_ image: NSImage) -> (CGRect, CGFloat) {
    guard let tiff = image.tiffRepresentation,
          let bmp = NSBitmapImageRep(data: tiff) else {
        return (CGRect(x: 0, y: 0, width: 1, height: 1), 1)
    }
    let w = bmp.pixelsWide, h = bmp.pixelsHigh
    guard w > 0, h > 0 else { return (CGRect(x: 0, y: 0, width: 1, height: 1), 1) }

    var minX = w, minY = h, maxX = -1, maxY = -1
    for y in 0..<h {
        for x in 0..<w {
            if let c = bmp.colorAt(x: x, y: y), c.alphaComponent > 0.02 {
                if x < minX { minX = x }
                if x > maxX { maxX = x }
                if y < minY { minY = y }
                if y > maxY { maxY = y }
            }
        }
    }
    guard maxX >= 0 else { return (CGRect(x: 0, y: 0, width: 1, height: 1), 1) }

    var sum: CGFloat = 0
    var n = 0
    for (bx, by) in [(0, 0), (w - 6, 0), (0, h - 6), (w - 6, h - 6)] {
        for dx in 0..<6 {
            for dy in 0..<6 {
                let x = min(max(bx + dx, 0), w - 1)
                let y = min(max(by + dy, 0), h - 1)
                if let c = bmp.colorAt(x: x, y: y) { sum += c.alphaComponent; n += 1 }
            }
        }
    }

    let box = CGRect(
        x: CGFloat(minX) / CGFloat(w),
        y: CGFloat(minY) / CGFloat(h),
        width: CGFloat(maxX - minX + 1) / CGFloat(w),
        height: CGFloat(maxY - minY + 1) / CGFloat(h)
    )
    return (box, n > 0 ? sum / CGFloat(n) : 1)
}

let (bbox, cornerAlpha) = analyze(img)

if rounded, cornerAlpha < 0.9 {
    FileHandle.standardError.write("""
    提示: 原图四角是透明的，说明它自带圆角。半径约为边长的 22.5% 时与 macOS 标准完全重合；
          偏小的话四角会残留透明月牙，那种情况请换一张直角满版的原图。

    """.data(using: .utf8)!)
}

// 源矩形：默认按内容包围盒裁掉透明留白
var src = NSRect(origin: .zero, size: img.size)
let covers = bbox.width >= 0.985 && bbox.height >= 0.985
if trim && !covers {
    src = NSRect(
        x: bbox.minX * img.size.width,
        y: (1 - bbox.minY - bbox.height) * img.size.height,   // 顶部原点 → 左下原点
        width: bbox.width * img.size.width,
        height: bbox.height * img.size.height
    )
    FileHandle.standardError.write(
        "裁边: 原图内容只占 \(Int(bbox.width * 100))% × \(Int(bbox.height * 100))%，已按内容边界裁齐\n"
            .data(using: .utf8)!)
}

let content = max(1, Int((Double(canvas) * ratio).rounded()))
let offset = (canvas - content) / 2
let inner = NSRect(x: offset, y: offset, width: content, height: content)

guard let rep = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: canvas, pixelsHigh: canvas,
    bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
    colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
) else { die("建不出位图") }
rep.size = NSSize(width: canvas, height: canvas)

guard let ctx = NSGraphicsContext(bitmapImageRep: rep) else { die("建不出绘图上下文") }
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = ctx
ctx.imageInterpolation = .high

// 透明底：这样 Dock 才看得到圆角外面
NSColor.clear.setFill()
NSRect(x: 0, y: 0, width: canvas, height: canvas).fill()

let radius = rounded ? CGFloat(content) * cornerRatio : 0
func shape(_ rect: NSRect) -> NSBezierPath {
    rounded ? NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius)
            : NSBezierPath(rect: rect)
}

// 投影先画：它要落在圆角外面，所以必须在不带裁剪的状态下绘制
if withShadow {
    let s = CGFloat(canvas) / 1024.0
    let sh = NSShadow()
    sh.shadowColor = NSColor.black.withAlphaComponent(0.5)
    sh.shadowBlurRadius = 28 * s
    sh.shadowOffset = NSSize(width: 0, height: -12 * s)
    NSGraphicsContext.saveGraphicsState()
    sh.set()
    NSColor.black.setFill()
    shape(inner).fill()
    NSGraphicsContext.restoreGraphicsState()
}

// 再画内容，限制在圆角形状里
NSGraphicsContext.saveGraphicsState()
shape(inner).addClip()
img.draw(in: inner, from: src, operation: .sourceOver, fraction: 1.0)
NSGraphicsContext.restoreGraphicsState()

NSGraphicsContext.restoreGraphicsState()

guard let data = rep.representation(using: .png, properties: [:]) else { die("编码 PNG 失败") }
try data.write(to: URL(fileURLWithPath: outPath))

print("ok  \(canvas)x\(canvas)  内容 \(content)px  边距 \(offset)px  圆角 \(rounded ? String(format: "%.1f", radius) : "无")  投影 \(withShadow ? "有" : "无")")
