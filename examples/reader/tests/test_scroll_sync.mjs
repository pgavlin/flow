import assert from 'node:assert/strict';
import test from 'node:test';
import { shouldWriteScrollPosition } from '../scroll-sync.mjs';

for (const [name, reset, previousTop, top, previousAck, ack, pending, expected] of [
  ['native acknowledgement must not roll Safari from 162 back to 119', false, 16, 119, 0, 1, 1, false],
  ['later unchanged snapshots must not replay the same stale offset', false, 119, 119, 1, 1, 0, false],
  ['ordinary snapshots must not clamp native overscroll back to 766', false, 766, 766, 7, 7, 0, false],
  ['a clamped native acknowledgement still must not cancel bounce', false, 738, 766, 6, 7, 7, false],
  ['engine navigation changes the DOM offset', false, 119, 400, 1, 1, 0, true],
  ['engine geometry corrections change the DOM offset', false, 800, 500, 1, 1, 0, true],
  ['unacknowledged native input blocks a competing snapshot', false, 119, 400, 1, 1, 2, false],
  ['scope changes override old native input', true, 119, 0, 1, 0, 2, true],
  ['mode changes restore the retained engine offset', true, 0, 400, 0, 0, 0, true],
  ['a no-op native acknowledgement does not write back', false, 119, 119, 1, 2, 2, false],
]) {
  test(name, () => assert.equal(
    shouldWriteScrollPosition(reset, previousTop, top, previousAck, ack, pending), expected,
  ));
}
