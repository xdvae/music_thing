// tunebox for iPhone. The app itself is Rust (libtunebox.a); this sets up
// what iOS needs from the outside — background audio, the lock screen and
// Control Center controls, haptics, the keyboard, the file picker, links —
// and then hands over to Rust, which runs the app from here on.

import AVFoundation
import UIKit

Glue.prepareAudio()
// runs once iOS has started the app (Rust starts it just below)
DispatchQueue.main.async { Glue.shared.start() }
tunebox_main()
