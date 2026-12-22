"""How long a click takes from compote to the loudspeaker and back into the microphone.

    python loop.py loop.wav loop.csv

The clicks are one a second, at 0 s, 1 s... of the sound played. Both files come from
`compote companion --speaker clicks.wav --microphone --audio loop.wav --timings loop.csv`.
"""

import array
import csv
import statistics
import sys
import wave

CHUNKS_PER_SECOND = 50

with wave.open(sys.argv[1]) as sound:
    rate = sound.getframerate()
    samples = array.array("h", sound.readframes(sound.getnframes()))
with open(sys.argv[2], newline="") as rows:
    rows = list(csv.DictReader(rows))

# Each piece of the microphone's sound: its first sample, how many, when it was captured.
pieces, first = [], 0
for row in rows:
    if row["stream"] == "microphone":
        count = int(row["bytes"]) // 2
        pieces.append((first, count, float(row["from_ms"])))
        first += count
clicks = [r for r in rows if r["stream"] == "speaker"][::CHUNKS_PER_SECOND]

delays = []
for click in clicks:
    sent = float(click["from_ms"])
    # The loudest sample of the 800 ms after it was sent, then the first one near as loud.
    window = [
        (time + i * 1000 / rate, abs(samples[first + i]))
        for first, count, time in pieces
        if sent - 50 <= time <= sent + 800
        for i in range(count)
        if first + i < len(samples) and sent <= time + i * 1000 / rate <= sent + 800
    ]
    if not window:
        continue
    peak = max(level for _, level in window)
    quiet = statistics.median(level for _, level in window)
    if peak < 500 or peak < 8 * quiet:
        print(f"click sent at {sent:.0f} ms: not heard")
        continue
    heard = next(time for time, level in window if level > peak / 3)
    delays.append(heard - sent)
    said = float(click["late_ms"])
    print(f"click sent at {sent:.0f} ms: heard after {heard - sent:.1f} ms, iOS said {said:.1f} ms")
if not delays:
    sys.exit("no click was heard: turn the volume up")
print(f"{len(delays)} of {len(clicks)} clicks, median {statistics.median(delays):.1f} ms")
