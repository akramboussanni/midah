<div align="center"><img src="static/logo.png" height=75 alt="Midah Soundboard, Audio Soundboard, Sound Effects"/></div>
<h1 align="center">Midah</h1>
<h6 align="center">simple soundboard with every sound imaginable, no virtual cable needed</h6>
<div align="center">
  <a href="https://github.com/akramboussanni/midah/releases/latest" target="_blank">
    <img src="https://img.shields.io/badge/Download-Latest%20Release-blue?style=for-the-badge&logo=github&logoColor=white" alt="Download Latest Release"/>
  </a>
</div>

<div align="center">
  <h3>  ^^^^^^^^ <b>press <a href="https://github.com/akramboussanni/midah/releases/latest">this</a> to download</b> ^^^^^^^^</h3>
</div>

### Support
Looking for help? Open an issue on the GitHub or join the [discord server!](https://discord.gg/9sj6EX8Usw)

### Core Features
- **Crossplatform**: Works natively on both Windows and [Linux](#linux)
- **Hyperoptimized**: Uses ~13mb of RAM, barely any CPU, and 8mb of storage.
- **Autoupdater**: You don't have to update everything yourself! Midah will look for new updates and prompt you to install them.
- **Hotkey System**: Play or stop sounds without even opening the app. On Wayland they go through your desktop, which asks you to approve each one once.
- **Sound Categorization**: Order your sounds with categories so your app doesn't stay messy.
- **Playback volume**: Set an output device to hear your own audios. Control output, playback and individual audio volume.
- **Local-only**: Play audio locally only and don't output it to your mic
- **Plays straight into your mic**: no VB-Cable. On Windows, Midah adds itself to your microphone the way Soundpad does, so every app hears your sounds without picking a device. On Linux with PipeWire and WirePlumber 0.5+, it works the same way: apps recording from your mic get your sounds too. Older setups get a "Midah Microphone" that becomes your default input while Midah is open.
- **Noise suppression**: optional voice isolation on your mic with [VoxLock](https://github.com/arbazsiddiqui/voxlock), so only your voice goes through, not people or noise around you. It learns your voice from the first 3 seconds of speech it hears. Your sounds are added after it, so they're never cut. The model (about 80 MB) downloads the first time you turn it on and runs on your CPU.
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
