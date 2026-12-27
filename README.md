<div align="center"><img src="static/logo.png" height=75 alt="Midah Soundboard, Audio Soundboard, Sound Effects"/></div>
<h1 align="center">Midah</h1>
<h6 align="center">Play sounds directly into your microphone. No virtual audio cable needed.</h6>
<div align="center">
  <a href="https://github.com/akramboussanni/midah/releases/latest" target="_blank">
    <img src="https://img.shields.io/badge/Download-Latest%20Release-blue?style=for-the-badge&logo=github&logoColor=white" alt="Download Latest Release"/>
  </a>
</div>

<div align="center">
  <h3>  ^^^^^^^^ <b>press <a href="https://github.com/akramboussanni/midah/releases/latest">this</a> to download</b> ^^^^^^^^</h3>
</div>

Midah mixes soundboard clips with your voice. Turn on **Play sounds into your mic** and the people in your call or game hear both. You don’t need to install or route audio through a separate virtual cable.

**Windows setup** — Click **Set up microphone** on the Sounds tab, choose the mic you use for voice chat, and click **Enable mic**. Approve the Windows admin prompt to install the effect. Until you do, only you hear the soundboard.

On Linux, **Play sounds into your mic** is on by default. With PipeWire and WirePlumber 0.5+, Midah filters your existing mic. If that’s unavailable, Midah creates a temporary **Midah Microphone** and makes it the default input while the app is open.

### Support
[Open a GitHub issue](https://github.com/akramboussanni/midah/issues) for help or to report a bug.

### Core Features
- **Crossplatform**: Works natively on both Windows and [Linux](#linux)
- **Hyperoptimized**: Uses ~13mb of RAM, barely any CPU, and 8mb of storage.
- **Autoupdater**: You don't have to update everything yourself! Midah will look for new updates and prompt you to install them.
- **Close to tray** in Settings → General keeps Midah, your mic processing and global hotkeys running when you click ×. Choose **Show Midah** or **Quit Midah** from the tray. The minimize button still works normally. Launching Midah again restores the existing window.
- **Hotkeys** let you play a clip, pause or stop the last sound played, resume the last sound paused, or stop everything. Assign keys in **Settings → Hotkeys**. On Wayland, your desktop may ask you to approve shortcuts.
- **Categories** let one clip appear in multiple folders without duplicating the file.
- **Playback volume** lets you adjust what you hear, what goes into your mic, and the volume of each clip.
- **Play local only** lets you preview a clip through your own output.
- **Noise suppression** runs locally. Choose a model in **Settings → General**. The waveform button shows only the modes available for that model. Midah mixes soundboard clips in after processing your voice.
  - **[DPDFNet2 HR and DPDFNet8 HR](https://github.com/ceva-ip/DPDFNet)** run at 48 kHz on x86-64 Linux. Start with DPDFNet2 HR (11 MB). DPDFNet8 HR (15 MB) offers stronger suppression at higher CPU cost. Both use ONNX Runtime, shared with VoxLock, and support Light, Balanced and Strong. Models download on first use.
  - **[DeepFilterNet3](https://github.com/Rikorose/DeepFilterNet/releases/tag/v0.5.6)** reduces keyboard and room noise on x86-64 Linux. Choose Off, Light, Balanced, or Strong. The first download is 53 MB.
  - **[VoxLock](https://github.com/arbazsiddiqui/voxlock)** isolates your voice from other speakers. Choose Off or Voice isolation. The first download is about 80 MB. It learns from three seconds of speech and stores the sample locally. You can retrain it in General.
- **Mic test** in Settings → General records up to eight seconds of your active microphone before and after suppression. Switch between Original and Filtered during playback. Playback goes to your local output only. The test stays in memory and clears when you leave General. Your normal live microphone remains connected during the test.
- **YouTube Integration**: Search and import audio directly from YouTube, no API key. Downloads use `yt-dlp` and `ffmpeg`, which are automatically installed.

### User Interface

<div align="center">
  <img src="static/cards.png" alt="Midah Main Interface" width="600"/>
  <p><em>Clean and intuitive interface for easy sound management</em></p>
</div>

<div align="center">
  <img src="static/list.png" alt="Midah Main Interface" width="600"/>
  <p><em>Alternative view if you prefer lists</em></p>
</div>


### YouTube Integration

<div align="center">
  <img src="static/yt.png" alt="YouTube Search Integration" width="600"/>
  <p><em>Search and import audio directly from YouTube videos</em></p>
</div>


---

### Linux
Linux builds (`.deb` and `.AppImage`) are on the [releases page](https://github.com/akramboussanni/midah/releases/latest). Midah needs PipeWire (or PulseAudio) and `pactl`.

### Requirements
Windows 10 or 11 (Midah asks for admin once, to add itself to your microphone), or Linux with PipeWire and `pactl` (from pipewire-pulse). yt-dlp and ffmpeg are installed automatically; the webview runtime comes with your OS.

### Building/Contributing
1. download the rust language
2. download the node latest version
3. clone project and open it
4. run `npm install`
5. run `npm run tauri dev` to test, run `npm run tauri build` to build
   


## Credits
- [VoxLock](https://github.com/arbazsiddiqui/voxlock) by Arbaz Siddiqui (Apache-2.0), fine-tuned from the REAL-TSE WeSep baseline by Ke Zhang. Midah's `crates/voxlock` is a Rust port of its streaming code.
- [ONNX Runtime](https://github.com/microsoft/onnxruntime) (MIT), downloaded when voice isolation is turned on.
