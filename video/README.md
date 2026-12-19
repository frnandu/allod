# Release videos ("What's new")

Remotion project that renders short 1280x720 videos of the Android app: a 3D phone (CSS 3D
transforms), the app's screens redrawn in React, captions, and for the NFC preview the app's own
animation rendered from its Kotlin code.

```sh
npm install
npx remotion studio                 # preview
npm run render                      # App52: the 0.6.0 "What's new" (out/allod-app-0.6.0.mp4)
npm run render:nfc                  # Nfc: the NFC tap-to-pay preview (out/allod-nfc-preview.mp4)
```

For a new release, copy `src/Video.tsx`: change the screens in `src/screens.tsx`, the captions
and the timing constants at the top. `src/Phone.tsx` is the phone; keep it still while a screen
is shown (no idle sway).

## The app's own animation (`tools/NfcFrames.kt`)

The NFC preview shows the app's real screens and particle effect, not a redraw. The harness
renders `ArrivingPane`, the Sending and Paid screens, `TravelingAmount` and `TapLight` offscreen,
frame by frame, to transparent PNGs:

1. Copy the app (`android/`, without `build` and `.gradle`) to a scratch directory, so the
   checkout stays clean, and put `tools/NfcFrames.kt` in
   `app/src/desktopTest/kotlin/net/allod/wallet/ui/`.
2. In the copy's `TravelingAmount.kt` comment out the `drawCrossing(time.value * FLIGHT_MS, …)`
   call, so no second glow shows while the grains leave (the tap's glow is enough).
3. `NFC_OUT=/some/dir ./gradlew :app:desktopTest --tests 'net.allod.wallet.ui.NfcFrames'`
4. Copy `payer/` and `payee/` to `public/frames/` (not in git, 28 MB).

The harness depends on those composables; update it when they change. Frame numbers at 30 fps
(tap 210, pay 270, the payer's amount leaves at 340, the payee's receives 30 frames later) are
repeated in `src/Nfc.tsx`.

## Music

Not in git. Generated with Suno V5 through taskfuel.ai (instrumental; do not name artists in the
style, Suno refuses those jobs). Prompts used:

- 0.6.0: "warm minimal electronic, soft pulsing analog bass, gentle arpeggiated synth plucks, airy
  pads, felt piano accents, light crisp percussion, hopeful sunrise feeling, calm confident,
  100 bpm, instrumental" (negative: EDM, risers, big drop, dubstep, epic, cinematic trailer,
  generic corporate, vocals, aggressive)
- NFC: "futuristic optimistic electronic with brazilian samba groove, light syncopated shaker and
  pandeiro percussion, surdo pulse, nylon guitar plucks, glassy synth arpeggios, warm airy pads,
  bright easy-going feel, 104 bpm, instrumental"

Mix with ffmpeg: trim to the video, `loudnorm=I=-18:TP=-2:LRA=11`, 0.3 s fade in, 1.8 s fade out.
Check Suno's terms before using generations commercially.
