import CoreML
import CoreVideo
import Foundation
import Metal
import Vision

// Camera background segmentation for Intel Macs, which have no ONNX Runtime
// build: Vision's person segmentation on the discrete GPU, never the CPU.
// It speaks the app's matting pipe (crates/matting/src/protocol.rs):
//
//   helper -> app   "MATT" u32 side u32 alpha_side          (once, when ready)
//   app -> helper   "FRAM" u32 side  then side*side*3 bytes RGB
//   app -> helper   "RSET"                                 (a new camera)
//   helper -> app   "ALPH" u32 alpha_side u8 present then alpha_side^2 f32

/// The square the app sends frames at (teams_matting::SIDE).
private let side = 512
/// The share of the mask that must be person for one to count as in view.
private let minPersonShare = 0.005

enum SegmentationError: LocalizedError {
    case noDiscreteGPU(String)
    case pipe(String)
    case vision(String)

    var errorDescription: String? {
        switch self {
        case .noDiscreteGPU(let found):
            return "No discrete GPU can run Vision's person segmentation (found: \(found)). Background effects stay off rather than run on the CPU."
        case .pipe(let what):
            return "The matting pipe broke: \(what)."
        case .vision(let what):
            return "Vision's person segmentation failed: \(what)."
        }
    }
}

/// A request pinned to the discrete GPU for every stage it has.
private func gpuRequest() throws -> VNGeneratePersonSegmentationRequest {
    let request = VNGeneratePersonSegmentationRequest()
    request.qualityLevel = .balanced
    request.outputPixelFormat = kCVPixelFormatType_OneComponent8
    for (stage, choices) in try request.supportedComputeStageDevices {
        let gpus = choices.compactMap { device -> MLGPUComputeDevice? in
            if case let .gpu(gpu) = device { return gpu }
            return nil
        }
        guard let gpu = gpus.first(where: { !$0.metalDevice.isLowPower }) else {
            throw SegmentationError.noDiscreteGPU(choices.map(\.description).joined(separator: ", "))
        }
        request.setComputeDevice(.gpu(gpu), for: stage)
        FileHandle.standardError.write(Data("segmenting \(stage.rawValue) on \(gpu.metalDevice.name)\n".utf8))
    }
    return request
}

private func readExactly(_ count: Int, into buffer: UnsafeMutableRawPointer) -> Bool {
    fread(buffer, 1, count, stdin) == count
}

private func readU32() throws -> UInt32 {
    var value: UInt32 = 0
    guard readExactly(4, into: &value) else { throw SegmentationError.pipe("the app closed it mid-message") }
    return UInt32(littleEndian: value)
}

private func write(_ data: Data) throws {
    let written = data.withUnsafeBytes { fwrite($0.baseAddress, 1, data.count, stdout) }
    guard written == data.count, fflush(stdout) == 0 else { throw SegmentationError.pipe("writing to the app failed") }
}

private func le(_ value: UInt32) -> Data {
    withUnsafeBytes(of: value.littleEndian) { Data($0) }
}

func runSegmentation() throws {
    let request = try gpuRequest()
    var handler = VNSequenceRequestHandler()
    var pixels: CVPixelBuffer?
    guard CVPixelBufferCreate(nil, side, side, kCVPixelFormatType_32BGRA, nil, &pixels) == kCVReturnSuccess, let frame = pixels else {
        throw SegmentationError.vision("allocating a \(side)px frame buffer")
    }
    var rgb = [UInt8](repeating: 0, count: side * side * 3)
    var reply = Data()
    try write(Data("MATT".utf8) + le(UInt32(side)) + le(UInt32(side)))

    var tag = [UInt8](repeating: 0, count: 4)
    while readExactly(4, into: &tag) {
        switch String(decoding: tag, as: UTF8.self) {
        case "RSET":
            // A new camera: no temporal state carries over.
            handler = VNSequenceRequestHandler()
            continue
        case "FRAM":
            break
        default:
            throw SegmentationError.pipe("expected a frame, got \(tag)")
        }
        let frameSide = try readU32()
        guard frameSide == UInt32(side) else { throw SegmentationError.pipe("a frame of side \(frameSide), not \(side)") }
        guard readExactly(rgb.count, into: &rgb) else { throw SegmentationError.pipe("the app closed it mid-frame") }

        CVPixelBufferLockBaseAddress(frame, [])
        if let base = CVPixelBufferGetBaseAddress(frame) {
            let stride = CVPixelBufferGetBytesPerRow(frame)
            let out = base.assumingMemoryBound(to: UInt8.self)
            for y in 0..<side {
                for x in 0..<side {
                    let i = (y * side + x) * 3, o = y * stride + x * 4
                    out[o] = rgb[i + 2]; out[o + 1] = rgb[i + 1]; out[o + 2] = rgb[i]; out[o + 3] = 255
                }
            }
        }
        CVPixelBufferUnlockBaseAddress(frame, [])

        do { try handler.perform([request], on: frame) } catch { throw SegmentationError.vision(error.localizedDescription) }
        guard let mask = request.results?.first?.pixelBuffer else { throw SegmentationError.vision("no mask for a frame") }
        // The mask covers the whole frame at Vision's own aspect (4:3 at
        // .balanced, whatever the input's), so it is resampled to the square.
        let (w, h) = (CVPixelBufferGetWidth(mask), CVPixelBufferGetHeight(mask))
        CVPixelBufferLockBaseAddress(mask, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(mask, .readOnly) }
        guard w > 0, h > 0, let base = CVPixelBufferGetBaseAddress(mask) else { throw SegmentationError.vision("an unreadable \(w)x\(h) mask") }
        let stride = CVPixelBufferGetBytesPerRow(mask)
        let src = base.assumingMemoryBound(to: UInt8.self)
        var alpha = [Float](repeating: 0, count: side * side)
        var person = 0
        let (sx, sy) = (Float(w) / Float(side), Float(h) / Float(side))
        for y in 0..<side {
            let fy = min(max((Float(y) + 0.5) * sy - 0.5, 0), Float(h - 1))
            let (y0, ty) = (Int(fy), fy - Float(Int(fy)))
            let y1 = min(y0 + 1, h - 1)
            for x in 0..<side {
                let fx = min(max((Float(x) + 0.5) * sx - 0.5, 0), Float(w - 1))
                let (x0, tx) = (Int(fx), fx - Float(Int(fx)))
                let x1 = min(x0 + 1, w - 1)
                let top = Float(src[y0 * stride + x0]) * (1 - tx) + Float(src[y0 * stride + x1]) * tx
                let bottom = Float(src[y1 * stride + x0]) * (1 - tx) + Float(src[y1 * stride + x1]) * tx
                let v = (top * (1 - ty) + bottom * ty) / 255
                if v > 0.5 { person += 1 }
                alpha[y * side + x] = v
            }
        }
        let present = Double(person) >= minPersonShare * Double(side * side)
        reply.removeAll(keepingCapacity: true)
        reply.append(contentsOf: Array("ALPH".utf8))
        reply.append(le(UInt32(side)))
        reply.append(present ? 1 : 0)
        alpha.withUnsafeBytes { reply.append(contentsOf: $0) }
        try write(reply)
    }
}
