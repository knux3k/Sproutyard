# Test tones (AUD-6)

`tone.ogg`, `tone.mp3` and `tone.flac` are the same quarter second of a 440 Hz sine, mono,
22,050 Hz, made for this repository with ffmpeg's `sine` generator (no recording or third-party
sound is in them) and encoded with libvorbis, libmp3lame and flac. Licence: CC0 1.0.

    ffmpeg -f lavfi -i "sine=frequency=440:duration=0.25:sample_rate=22050" -ac 1 \
      -map_metadata -1 -fflags +bitexact -flags:a +bitexact -c:a <libvorbis|libmp3lame|flac> tone.<ext>

`tests/formats.rs` decodes each and pins the sample counts.
