# Sound round the head

Panning tells left from right only. `SoundHead {radius, near_field}` on the entity with the
`AudioListener` (the head) places each sound round a model head (decision 0508): the far ear
hears it up to 0.66 ms late, the head shades the far ear's treble, the outer ear darkens
sound from behind and cuts a notch that rises with the source (6 kHz below, 10 kHz above),
and inside 1 m the near ear is louder (`near_field` 0..1). `radius` is metres (0.0875).

The player chooses, not the scene: setting `audio.direction` is `auto` (round the head while
a headset reports the head, panned on speakers), `pan` or `head` (headphones). From Rust,
`Player::set_direction(SoundDirection::Head)`. Sources that follow an entity are placed;
point one-shots and `SoundField`s stay panned. A stereo file is heard as its mono mix.

Check without ears: `audio_render` with a settings file whose `values` hold
`"audio.direction": "head"` renders it; `cargo test -p engine-audio --test head` measures front and back, up and down,
the delay between the ears and clicks while the head turns. Only a person in a headset can
say it sounds right (owner session OWN-2 and OWN-3).
