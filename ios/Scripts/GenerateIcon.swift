import AppKit
_ = NSApplication.shared
let source = NSImage(contentsOfFile: "assets/boar-1024.png")!
let bitmap = CGContext(data: nil, width: 1024, height: 1024, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(cgContext: bitmap, flipped: false)
NSColor.white.setFill()
NSRect(x:0,y:0,width:1024,height:1024).fill()
source.draw(in: NSRect(x:-102,y:-102,width:1228,height:1228))
NSGraphicsContext.restoreGraphicsState()
let rep = NSBitmapImageRep(cgImage: bitmap.makeImage()!)
let data = rep.representation(using: .png, properties: [:])!
for path in ["ios/BoarNote/Assets.xcassets/AppIcon.appiconset/Icon.png", "ios/BoarNote/Assets.xcassets/BoarMark.imageset/Icon.png"] { try data.write(to: URL(fileURLWithPath:path)) }
