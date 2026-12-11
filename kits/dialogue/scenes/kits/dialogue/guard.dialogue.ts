import { dialogue } from "./dialogue";
export default dialogue("scenes/kits/dialogue/guard.dialogue.ts", `
# The bridge guard, the kit's example. Keep the two lines above as they are in your own
# files (with your file's path), so a refusal names the right line.
# Three endings: the nodes pay, joke and left.

== start
Guard: Halt. The bridge is closed after dark.
[guard.met] Guard: You again.
~ set guard.met = true
Guard: Five coins and I never saw you.
[coins >= 5] * Pay five coins. -> pay
[coins < 5] * I am short of coins. -> short
* Never mind. -> left

== pay
~ add coins -5
~ emit bridge.open
Guard: Go on, and mind the third plank.

== short
Guard: Then the bridge stays closed.
* Tell a joke instead. -> joke
* Walk away. -> left

== joke
You: Why did the plank cross the river?
Guard: It was bored. Everyone knows that one.
~ set guard.friend = true
~ emit bridge.open
Guard: Fine. Go. You owe me a better joke.

== left
: You walk back up the road.
`);
