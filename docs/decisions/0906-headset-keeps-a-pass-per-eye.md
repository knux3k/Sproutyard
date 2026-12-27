# 0906: The headset keeps a pass per eye; one pass measured slower on a card

Date: 2026-12-27. Status: accepted. On decisions 0190 (OpenXR), 0285 (single-pass stereo) and
0412 (warm-up). Focuses 3 (performance) and 4 (graphics).

## Question

The headset loop draws each eye in its own render pass. Multiview draws both in one pass into a
two-layer image. Is that faster?

## Built and measured

A branch (pull request 611, closed, branch kept) asked the OpenXR device for multiview, made one
two-layer swapchain, drew the camera shots after the eyes and warmed the stereo pipelines. Each
eye equalled a pass per eye exactly (largest difference 0), and in the simulated headset 119 of
119 drawn frames went out in one pass.

A mid-range desktop card, Vulkan, release build, 1600 shapes, MSAA 4, 300 frames, ranges of six
medians, in ms:

| Per eye | Way | Main pass(es) on the card | CPU prepare and record |
| --- | --- | --- | --- |
| 1440x1440 | a pass per eye | 0.65 to 0.96 | 0.65 to 0.70 |
| 1440x1440 | one pass | 1.17 to 1.18 | 0.64 to 0.66 |
| 2480x2480 | a pass per eye | 1.64 to 1.65 | 0.70 to 0.72 |
| 2480x2480 | one pass | 3.08 to 3.10 | 0.69 to 0.74 |

One pass is nearly twice as slow on the card at 2480x2480 and saves nothing on the CPU: one
culler already serves both eyes, and the draws are instanced (68 draw calls against 102). On a
software card it was about 20 % slower.

## Decision

The headset keeps a swapchain and a pass per eye. One pass would also have needed a changed
`unsafe` call for the layered swapchain image, which a slower path does not justify.

## Not known

- Why one pass is slower. Only the main pass was timed, not the whole frame.
- Other cards, and a standalone headset's own GPU, where multiview may do better.
- The other one-pass path (0285, `bench --eyes 2`) has no number from a hardware card either.
