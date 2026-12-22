import AVFoundation
import MediaPlayer
import UIKit
import UniformTypeIdentifiers

/// The iPhone side of tunebox. It asks Rust for small requests ("open this
/// link", "vibrate", "show the keyboard") many times a second, and for the
/// song playing twice a second; button presses go back with tunebox_command.
final class Glue: NSObject, UIDocumentPickerDelegate {
    static let shared = Glue()

    private var lastId = ""
    private var lastCover = ""
    private var artwork: MPMediaItemArtwork?
    private let keys = KeyCatcher()
    private var keyboardHeight: CGFloat = 0
    private var lastInsets = (Int32(-1), Int32(-1), Int32(-1))

    /// Play through the speaker even with the silent switch on, and keep
    /// playing in the background.
    static func prepareAudio() {
        let s = AVAudioSession.sharedInstance()
        try? s.setCategory(.playback, mode: .default, options: [])
        try? s.setActive(true)
    }

    func start() {
        setUpRemote()
        let nc = NotificationCenter.default
        nc.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { _ in tunebox_save() }
        nc.addObserver(forName: UIApplication.willTerminateNotification, object: nil, queue: .main) { _ in tunebox_save() }
        nc.addObserver(forName: UIResponder.keyboardWillChangeFrameNotification, object: nil, queue: .main) { [weak self] n in
            guard let self, let end = n.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect else { return }
            let screen = UIScreen.main.bounds
            self.keyboardHeight = max(0, screen.maxY - end.minY)
            self.sendInsets()
        }
        nc.addObserver(forName: UIResponder.keyboardWillHideNotification, object: nil, queue: .main) { [weak self] _ in
            self?.keyboardHeight = 0
            self?.sendInsets()
        }
        nc.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: .main) { n in
            // a call or an alarm: pause
            if let raw = n.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
               AVAudioSession.InterruptionType(rawValue: raw) == .began {
                tunebox_command(5, 0)
            }
        }
        Timer.scheduledTimer(withTimeInterval: 1.0 / 30.0, repeats: true) { [weak self] _ in self?.pollRequests() }
        Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { [weak self] _ in
            self?.sendInsets()
            self?.updateNowPlaying()
        }
    }

    private var window: UIWindow? {
        UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap { $0.windows }
            .first { $0.isKeyWindow } ?? UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }.first?.windows.first
    }

    // MARK: screen edges and keyboard

    private func sendInsets() {
        guard let w = window else { return }
        let scale = w.screen.scale
        let i = w.safeAreaInsets
        let v = (Int32(i.top * scale), Int32(i.bottom * scale), Int32(keyboardHeight * scale))
        if v != lastInsets {
            lastInsets = v
            tunebox_insets(v.0, v.1, v.2)
        }
    }

    // MARK: requests from Rust

    private func pollRequests() {
        guard let p = tunebox_take_requests() else { return }
        let s = String(cString: p)
        tunebox_free(p)
        if s.isEmpty { return }
        for line in s.split(separator: "\n") {
            let parts = line.split(separator: "\t", maxSplits: 1).map(String.init)
            let arg = parts.count > 1 ? parts[1] : ""
            switch parts.first ?? "" {
            case "url":
                if let u = URL(string: arg) { UIApplication.shared.open(u) }
            case "pick":
                pickFile()
            case "haptic":
                haptic(arg)
            case "keyboard":
                showKeyboard(arg == "1")
            default:
                break
            }
        }
    }

    private func haptic(_ kind: String) {
        switch kind {
        case "strong":
            UIImpactFeedbackGenerator(style: .heavy).impactOccurred()
        case "tick":
            UISelectionFeedbackGenerator().selectionChanged()
        default:
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
        }
    }

    private func showKeyboard(_ on: Bool) {
        guard let w = window else { return }
        if on {
            if keys.superview == nil {
                keys.frame = CGRect(x: 0, y: 0, width: 1, height: 1)
                w.addSubview(keys)
            }
            keys.becomeFirstResponder()
        } else {
            keys.resignFirstResponder()
        }
    }

    // MARK: importing a file (Spotify export)

    private func pickFile() {
        guard let root = window?.rootViewController else { return }
        let types: [UTType] = [.json, .commaSeparatedText, .plainText, .data]
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: types, asCopy: true)
        picker.delegate = self
        picker.allowsMultipleSelection = false
        root.present(picker, animated: true)
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        guard let url = urls.first else { return }
        DispatchQueue.global().async {
            guard let data = try? Data(contentsOf: url), data.count < 50 * 1024 * 1024 else { return }
            let text = String(decoding: data, as: UTF8.self)
            url.lastPathComponent.withCString { n in
                text.withCString { t in tunebox_picked_file(n, t) }
            }
        }
    }

    // MARK: lock screen and Control Center

    private func setUpRemote() {
        let c = MPRemoteCommandCenter.shared()
        c.playCommand.addTarget { _ in tunebox_command(4, 0); return .success }
        c.pauseCommand.addTarget { _ in tunebox_command(5, 0); return .success }
        c.togglePlayPauseCommand.addTarget { _ in tunebox_command(0, 0); return .success }
        c.nextTrackCommand.addTarget { _ in tunebox_command(1, 0); return .success }
        c.previousTrackCommand.addTarget { _ in tunebox_command(2, 0); return .success }
        c.changePlaybackPositionCommand.addTarget { e in
            guard let e = e as? MPChangePlaybackPositionCommandEvent else { return .commandFailed }
            tunebox_command(3, Int64(e.positionTime * 1000))
            return .success
        }
    }

    /// "id␟title␟artist␟playing␟posMs␟durMs␟coverUrl"
    private func updateNowPlaying() {
        guard let p = tunebox_now_playing() else { return }
        let s = String(cString: p)
        tunebox_free(p)
        let f = s.components(separatedBy: "\u{1f}")
        let center = MPNowPlayingInfoCenter.default()
        guard f.count >= 7 else {
            if !lastId.isEmpty {
                lastId = ""
                center.nowPlayingInfo = nil
            }
            return
        }
        let (id, title, artist, cover) = (f[0], f[1], f[2], f[6])
        let playing = f[3] == "1"
        let pos = (Double(f[4]) ?? 0) / 1000
        let dur = (Double(f[5]) ?? 0) / 1000
        if id != lastId {
            lastId = id
            artwork = nil
        }
        if cover != lastCover {
            lastCover = cover
            loadArtwork(cover, for: id)
        }
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: title,
            MPMediaItemPropertyArtist: artist,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: pos,
            MPNowPlayingInfoPropertyPlaybackRate: playing ? 1.0 : 0.0,
        ]
        if dur > 0 { info[MPMediaItemPropertyPlaybackDuration] = dur }
        if let a = artwork { info[MPMediaItemPropertyArtwork] = a }
        center.nowPlayingInfo = info
        center.playbackState = playing ? .playing : .paused
    }

    private func loadArtwork(_ url: String, for id: String) {
        guard let u = URL(string: url) else { return }
        URLSession.shared.dataTask(with: u) { [weak self] data, _, _ in
            guard let data, var img = UIImage(data: data) else { return }
            // YouTube covers are 4:3 with bars: keep the middle square
            if let cg = img.cgImage {
                let w = CGFloat(cg.width), h = CGFloat(cg.height)
                var side = min(w, h)
                if abs(w / h - 4.0 / 3.0) < 0.05 { side = h * 3 / 4 }
                let r = CGRect(x: (w - side) / 2, y: (h - side) / 2, width: side, height: side)
                if let c = cg.cropping(to: r) { img = UIImage(cgImage: c) }
            }
            let art = MPMediaItemArtwork(boundsSize: img.size) { _ in img }
            DispatchQueue.main.async {
                guard let self, self.lastId == id else { return }
                self.artwork = art
                self.lastId = ""  // refresh on the next update
                self.lastId = id
                self.updateNowPlaying()
            }
        }.resume()
    }
}

/// An invisible view that owns the keyboard and passes what's typed to Rust.
final class KeyCatcher: UIView, UIKeyInput {
    override var canBecomeFirstResponder: Bool { true }
    var hasText: Bool { true }
    var autocorrectionType: UITextAutocorrectionType = .no
    var autocapitalizationType: UITextAutocapitalizationType = .none
    var spellCheckingType: UITextSpellCheckingType = .no
    var returnKeyType: UIReturnKeyType = .search

    func insertText(_ text: String) {
        if text == "\n" {
            tunebox_key(1)
        } else {
            text.withCString { tunebox_text($0) }
        }
    }

    func deleteBackward() {
        tunebox_key(0)
    }
}
