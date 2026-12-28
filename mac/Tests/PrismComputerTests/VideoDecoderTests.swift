import CoreMedia
import Foundation
import Testing
import VideoToolbox

@testable import PrismComputer

/// One grey picture as the runtime sends it: H.264 with a start code before each unit.
enum GreyPicture {
    static func h264(width: Int32, height: Int32) throws -> Data {
        var session: VTCompressionSession?
        VTCompressionSessionCreate(allocator: nil, width: width, height: height, codecType: kCMVideoCodecType_H264, encoderSpecification: nil, imageBufferAttributes: nil,
                                   compressedDataAllocator: nil, outputCallback: nil, refcon: nil, compressionSessionOut: &session)
        let encoder = try #require(session)
        var buffer: CVPixelBuffer?
        CVPixelBufferCreate(nil, Int(width), Int(height), kCVPixelFormatType_32BGRA, [kCVPixelBufferIOSurfacePropertiesKey: [:]] as CFDictionary, &buffer)
        let pixels = try #require(buffer)
        CVPixelBufferLockBaseAddress(pixels, [])
        memset(CVPixelBufferGetBaseAddress(pixels), 128, CVPixelBufferGetDataSize(pixels))
        CVPixelBufferUnlockBaseAddress(pixels, [])
        nonisolated(unsafe) var data = Data()
        VTCompressionSessionEncodeFrame(encoder, imageBuffer: pixels, presentationTimeStamp: .zero, duration: .invalid, frameProperties: nil, infoFlagsOut: nil) { _, _, sample in
            if let sample { data = annexB(sample) }
        }
        VTCompressionSessionCompleteFrames(encoder, untilPresentationTimeStamp: .invalid)
        VTCompressionSessionInvalidate(encoder)
        return data
    }

    private static func annexB(_ sample: CMSampleBuffer) -> Data {
        let start = Data([0, 0, 0, 1])
        var data = Data()
        for index in 0..<2 {
            var (bytes, size): (UnsafePointer<UInt8>?, Int) = (nil, 0)
            CMVideoFormatDescriptionGetH264ParameterSetAtIndex(CMSampleBufferGetFormatDescription(sample)!, parameterSetIndex: index, parameterSetPointerOut: &bytes,
                                                               parameterSetSizeOut: &size, parameterSetCountOut: nil, nalUnitHeaderLengthOut: nil)
            data += start + Data(bytes: bytes!, count: size)
        }
        var body = [UInt8]((try? CMSampleBufferGetDataBuffer(sample)!.dataBytes()) ?? Data())[...]
        while body.count > 4 {
            let size = body.prefix(4).reduce(0) { $0 << 8 | Int($1) }
            data += start + Data(body.dropFirst(4).prefix(size))
            body = body.dropFirst(4 + size)
        }
        return data
    }
}

@Suite struct VideoDecoderTests {
    @Test func splitsUnitsAtBothStartCodes() {
        let units = VideoDecoder.units(in: Data([0, 0, 0, 1, 9, 16, 0, 0, 1, 5, 7, 0, 0, 0, 1, 6]))
        #expect(units.map([UInt8].init) == [[9, 16], [5, 7], [6]])
        #expect(VideoDecoder.units(in: Data([1, 2, 3])).isEmpty)
    }

    @Test func aPictureWithoutItsFormatIsLeftOut() {
        var decoder = VideoDecoder()
        let sample = decoder.sample(Data([0, 0, 0, 1, 0x65, 1, 2]))
        #expect(sample == nil)
    }

    @Test func macOSCanShowWhatTheRuntimeSends() throws {
        var decoder = VideoDecoder()
        let made = decoder.sample(try GreyPicture.h264(width: 320, height: 240))
        let sample = try #require(made)
        #expect(decoder.size == CGSize(width: 320, height: 240))
        var session: VTDecompressionSession?
        VTDecompressionSessionCreate(allocator: nil, formatDescription: CMSampleBufferGetFormatDescription(sample)!, decoderSpecification: nil,
                                     imageBufferAttributes: [kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA] as CFDictionary, outputCallback: nil, decompressionSessionOut: &session)
        nonisolated(unsafe) var middle: UInt8?
        VTDecompressionSessionDecodeFrame(try #require(session), sampleBuffer: sample, flags: [], infoFlagsOut: nil) { _, _, picture, _, _ in
            guard let picture else { return }
            CVPixelBufferLockBaseAddress(picture, .readOnly)
            defer { CVPixelBufferUnlockBaseAddress(picture, .readOnly) }
            middle = CVPixelBufferGetBaseAddress(picture)!.load(fromByteOffset: 120 * CVPixelBufferGetBytesPerRow(picture) + 640, as: UInt8.self)
        }
        VTDecompressionSessionWaitForAsynchronousFrames(try #require(session))
        #expect(abs(Int(try #require(middle)) - 128) < 8)
    }
}
