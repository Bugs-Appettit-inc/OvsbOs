#!/usr/bin/env python3
"""genmedia.py — gera a midia de teste dos apps do item 20 (Fase 7).

  userland/build/test.wav     — melodia 44,1 kHz S16 stereo, 4 s
                                (440/660/880/550 Hz, 1 s cada). O
                                /dev/dsp so aceita 48 kHz: o wavplay
                                tem que reamostrar (prova do resampler).
  userland/build/test-vid.wav — audio do video: 440 Hz 2,5 s + 880 Hz
                                2,5 s, 44,1 kHz S16 stereo.
  userland/build/test.ovv     — video ORRV: 160x120 RGB24, 12 fps,
                                5 s (60 frames), testsrc do ffmpeg.
                                Header: magic "ORRV", u32 w, u32 h,
                                u32 fps, u32 nframes (little-endian),
                                seguido dos frames RGB24 crus.

Uso: python3 tools/genmedia.py
Requer: ffmpeg (testsrc) + python3 (wave/struct/math).
"""
import math
import os
import struct
import subprocess
import wave

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.join(HERE, "..")
BUILD = os.path.join(ROOT, "userland", "build")


def melody(path, notes, rate=44100):
    """notes: [(freq_hz, segundos)]. Seno stereo S16, amplitude 12000."""
    frames = []
    for freq, dur in notes:
        n = int(rate * dur)
        for i in range(n):
            s = int(12000 * math.sin(2.0 * math.pi * freq * i / rate))
            frames.append(struct.pack("<hh", s, s))
    with wave.open(path, "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(b"".join(frames))
    print("wav:", path, os.path.getsize(path), "bytes")


def video(path, w=160, h=120, fps=12, dur=5):
    raw = os.path.join(BUILD, "test.ovv.raw")
    subprocess.run([
        "ffmpeg", "-v", "error", "-y",
        "-f", "lavfi", "-i",
        f"testsrc=duration={dur}:size={w}x{h}:rate={fps}",
        "-f", "rawvideo", "-pix_fmt", "rgb24", raw,
    ], check=True)
    data = open(raw, "rb").read()
    nframes = len(data) // (w * h * 3)
    assert nframes == fps * dur, (nframes, fps * dur)
    with open(path, "wb") as f:
        f.write(b"ORRV")
        f.write(struct.pack("<IIII", w, h, fps, nframes))
        f.write(data)
    os.remove(raw)
    print("ovv:", path, os.path.getsize(path), "bytes,",
          f"{w}x{h} {fps}fps {nframes} frames")


os.makedirs(BUILD, exist_ok=True)
melody(os.path.join(BUILD, "test.wav"),
       [(440, 1.0), (660, 1.0), (880, 1.0), (550, 1.0)])
melody(os.path.join(BUILD, "test-vid.wav"),
       [(440, 2.5), (880, 2.5)])
video(os.path.join(BUILD, "test.ovv"))
