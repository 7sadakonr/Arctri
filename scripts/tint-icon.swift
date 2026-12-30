// Turns the app icon orange, so a build that is installed beside Arctri is told apart at a glance.
//   swift scripts/tint-icon.swift <in.png> <out.png>
import CoreImage
import Foundation

let args = CommandLine.arguments
let input = CIImage(contentsOf: URL(fileURLWithPath: args[1]))!
let tinted = input.applyingFilter("CIColorMatrix", parameters: [
    "inputRVector": CIVector(x: 1.3, y: 0, z: 0, w: 0),
    "inputGVector": CIVector(x: 0, y: 0.62, z: 0, w: 0),
    "inputBVector": CIVector(x: 0, y: 0, z: 0.16, w: 0),
])
try CIContext().writePNGRepresentation(
    of: tinted, to: URL(fileURLWithPath: args[2]), format: .RGBA8, colorSpace: CGColorSpace(name: CGColorSpace.sRGB)!)
