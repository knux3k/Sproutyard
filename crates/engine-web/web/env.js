// The one import QuickJS compiled for a page asks of its host: microseconds since 1970
// (decision 0587). Scripts cannot read the clock (their sandbox has no Date.now); QuickJS
// itself asks for it only to time interrupts.
export function __rquickjs_host_now_us() {
  return Date.now() * 1000;
}
