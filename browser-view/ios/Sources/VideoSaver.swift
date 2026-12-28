import AVFoundation

/// Puts downloaded videos and files in the app's folder, which the Files app shows.
enum VideoSaver {
  static func folder() throws -> URL {
    try FileManager.default.url(
      for: .documentDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
  }

  static func save(
    video: String, audio: String?, name: String, done: @escaping (Result<URL, Error>) -> Void
  ) {
    let source = URL(fileURLWithPath: video)
    do {
      let target = try freePlace(name, audio == nil ? source.pathExtension : "mp4")
      guard let audio = audio else {
        try FileManager.default.moveItem(at: source, to: target)
        done(.success(target))
        return
      }
      try join(source, URL(fileURLWithPath: audio), into: target, done)
    } catch {
      done(.failure(error))
    }
  }

  /// "name.mp4", or "name 2.mp4" if that is taken.
  static func freePlace(_ name: String, _ ending: String) throws -> URL {
    let folder = try self.folder()
    let ending = ending.isEmpty ? "" : ".\(ending)"
    var place = folder.appendingPathComponent("\(name)\(ending)")
    var number = 2
    while FileManager.default.fileExists(atPath: place.path) {
      place = folder.appendingPathComponent("\(name) \(number)\(ending)")
      number += 1
    }
    return place
  }

  /// Makes one file of the picture and the sound, without changing either.
  private static func join(
    _ video: URL, _ audio: URL, into target: URL, _ done: @escaping (Result<URL, Error>) -> Void
  ) throws {
    let both = AVMutableComposition()
    for (file, kind) in [(video, AVMediaType.video), (audio, AVMediaType.audio)] {
      let asset = AVURLAsset(url: file)
      guard let track = asset.tracks(withMediaType: kind).first,
        let copy = both.addMutableTrack(
          withMediaType: kind, preferredTrackID: kCMPersistentTrackID_Invalid)
      else { throw CocoaError(.fileReadCorruptFile) }
      try copy.insertTimeRange(track.timeRange, of: track, at: .zero)
      if kind == .video { copy.preferredTransform = track.preferredTransform }
    }
    guard let export = AVAssetExportSession(asset: both, presetName: AVAssetExportPresetPassthrough)
    else { throw CocoaError(.fileWriteUnknown) }
    export.outputURL = target
    export.outputFileType = .mp4
    export.exportAsynchronously {
      if export.status == .completed {
        done(.success(target))
      } else {
        done(.failure(export.error ?? CocoaError(.fileWriteUnknown)))
      }
    }
  }
}
