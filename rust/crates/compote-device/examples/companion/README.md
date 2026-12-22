# compote companion (prototype)

An iOS app that sends the iPhone's camera and microphone to the computer and plays the
computer's sound, for `compote companion` (TASK-240b). It is research, not a finished feature.

- It listens on `127.0.0.1` of the device only, which `compote` reaches over USB. Nothing on
  the network can connect.
- It listens only when compote launched it, with a token made for that launch. Any app of the
  device could reach the port, so each side proves that it holds the token (HMAC-SHA256 over two
  nonces) before anything else is said; the token itself is never sent through the port.
- Nothing is captured before the computer asks, capture stops when it leaves or says nothing
  for 5 s, and the screen shows what is being sent.
- `../../src/companion/wire.rs` describes the protocol.

## Build, sign, install

From this directory, with the phone plugged in and unlocked:

```console
$ compote dev build                                # unsigned, to check that it builds
$ compote dev run --usb --no-launch                # builds, signs, installs
$ compote dev run --usb --no-launch --env background   # the same with the audio background mode
```

The two have the same bundle ID: the second replaces the first, and the permissions stay.

## Measure

`compote companion` launches the app itself. Opened from the home screen it does nothing.

```console
$ ffmpeg -f lavfi -i "aevalsrc='if(lt(mod(t,1),0.02),0.8*sin(2*PI*1000*t),0)':s=48000:d=20" -c:a pcm_s16le clicks.wav
$ compote companion --camera --microphone --seconds 60 --video v.h264 --audio m.wav --timings t.csv
$ compote companion --speaker clicks.wav --timings s.csv
$ compote companion --speaker clicks.wav --microphone --audio loop.wav --timings loop.csv --seconds 20
$ python loop.py loop.wav loop.csv
```

- Camera and microphone: from the time AVFoundation gives the frame or the sound to its
  complete arrival in compote. Exposure, decoding and display are not in it.
- Speaker: from compote sending a piece of sound to it being heard, by iOS's own estimate. It
  includes the 60 ms compote sends ahead so that the app never runs dry.
- `loop.py` checks that estimate without trusting iOS: the clicks are heard by the microphone.
- The two clocks are compared as NTP does, every 500 ms, keeping the shortest round trip of the
  last 10 s. The error is at most half of it, which compote prints.

For the background and the lock screen, leave
`compote companion --camera --microphone --timings bg.csv` running and watch its lines while
going to the home screen for 60 s and back, then locking for 60 s and unlocking. Do it with
each of the two builds. `camera STOPPED` with the app still answering means that iOS stopped
the camera alone; `the whole app STOPPED` means that it suspended the app.
