import CoreMedia
import Foundation

/// Turns the runtime's H.264 stream, where a start code comes before each unit, into samples that macOS can show.
struct VideoDecoder {
    private var format: CMVideoFormatDescription?
    private(set) var size = CGSize.zero

    mutating func sample(_ data: Data) -> CMSampleBuffer? {
        let units = Self.units(in: data)
        let sets = units.filter { [7, 8].contains($0.first.map { $0 & 0x1F } ?? 0) }
        if sets.count >= 2 { readFormat(sets) }
        guard let format else { return nil }
        // macOS takes the length of each unit in place of its start code.
        var body = Data()
        for unit in units where ![7, 8, 9].contains(unit.first.map { $0 & 0x1F } ?? 0) {
            withUnsafeBytes(of: UInt32(unit.count).bigEndian) { body.append(contentsOf: $0) }
            body.append(unit)
        }
        guard !body.isEmpty else { return nil }
        var block: CMBlockBuffer?
        guard CMBlockBufferCreateWithMemoryBlock(allocator: nil, memoryBlock: nil, blockLength: body.count, blockAllocator: nil, customBlockSource: nil, offsetToData: 0,
                                                 dataLength: body.count, flags: 0, blockBufferOut: &block) == noErr, let block,
              body.withUnsafeBytes({ CMBlockBufferReplaceDataBytes(with: $0.baseAddress!, blockBuffer: block, offsetIntoDestination: 0, dataLength: body.count) }) == noErr
        else { return nil }
        var sample: CMSampleBuffer?
        var length = body.count
        guard CMSampleBufferCreateReady(allocator: nil, dataBuffer: block, formatDescription: format, sampleCount: 1, sampleTimingEntryCount: 0, sampleTimingArray: nil,
                                        sampleSizeEntryCount: 1, sampleSizeArray: &length, sampleBufferOut: &sample) == noErr, let sample else { return nil }
        if let list = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: true) as? [NSMutableDictionary] {
            list.first?[kCMSampleAttachmentKey_DisplayImmediately] = true
        }
        return sample
    }

    private mutating func readFormat(_ sets: [Data]) {
        guard let first = sets.first(where: { $0[$0.startIndex] & 0x1F == 7 }), let second = sets.first(where: { $0[$0.startIndex] & 0x1F == 8 }) else { return }
        let (a, b) = ([UInt8](first), [UInt8](second))
        var next: CMVideoFormatDescription?
        a.withUnsafeBufferPointer { a in
            b.withUnsafeBufferPointer { b in
                _ = CMVideoFormatDescriptionCreateFromH264ParameterSets(allocator: nil, parameterSetCount: 2, parameterSetPointers: [a.baseAddress!, b.baseAddress!],
                                                                        parameterSetSizes: [a.count, b.count], nalUnitHeaderLength: 4, formatDescriptionOut: &next)
            }
        }
        guard let next else { return }
        format = next
        let pixels = CMVideoFormatDescriptionGetDimensions(next)
        size = CGSize(width: Int(pixels.width), height: Int(pixels.height))
    }

    /// The units between the start codes `00 00 01` and `00 00 00 01`.
    static func units(in data: Data) -> [Data] {
        let bytes = [UInt8](data)
        var starts: [(code: Int, body: Int)] = []
        var i = 0
        while i + 2 < bytes.count {
            if bytes[i] == 0, bytes[i + 1] == 0, bytes[i + 2] == 1 {
                starts.append((i > 0 && bytes[i - 1] == 0 ? i - 1 : i, i + 3))
                i += 3
            } else { i += 1 }
        }
        return starts.indices.map { index in Data(bytes[starts[index].body..<(index + 1 < starts.count ? starts[index + 1].code : bytes.count)]) }.filter { !$0.isEmpty }
    }
}
