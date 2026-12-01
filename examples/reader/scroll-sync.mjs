// An acknowledgement mirrors browser input; it is not a new engine scroll
// command. Safari may have advanced (or bounced) before the acknowledgement.
// Only a scope/mode reset or an independently changed engine offset owns a
// writeback, and the latter must not overwrite native input still in flight.
export function shouldWriteScrollPosition(reset, previousTop, top, previousAck, ack, pending) {
  return reset || (top !== previousTop && ack === previousAck && ack >= pending);
}
