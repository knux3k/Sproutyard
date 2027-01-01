// The test's days: lines of [samples to wait, tool, x, z, x, z, ...]; tool 0 digs, 1 banks,
// 2 sows. Points are 3 m apart at most, as a finger draws them.
const WEST = [6.2, 5.0, 5.0, 7.0, 4.2, 9.6];
const SOUTHWEST = [9.4, 11.6, 7.4, 13.4, 4.6, 15.9];
const NORTHEAST = [5.4, 4.0, 8.0, 3.4, 11.0, 3.3, 14.0, 4.2, 15.6, 4.7];
const EAST = [9.3, 8.0, 11.5, 9.2, 14.0, 10.6, 16.2, 11.2];
const SOUTHEAST = [9.6, 12.8, 11.6, 14.2, 13.6, 15.6, 16.0, 17.0];

/** Key F1: two trees a day, with the earlier yous beside you. */
export const TOGETHER: number[][][] = [
  [[5, 0, ...WEST], [2, 0, ...NORTHEAST]], [[5, 0, ...EAST], [2, 0, ...SOUTHEAST]], [[5, 0, ...SOUTHWEST]],
];
/** Key F2: everything in one day, as fast as it can be drawn. */
export const ALONE: number[][][] = [
  [[5, 0, ...WEST], [2, 0, ...NORTHEAST], [2, 0, ...EAST], [2, 0, ...SOUTHEAST], [2, 0, ...SOUTHWEST]],
];
