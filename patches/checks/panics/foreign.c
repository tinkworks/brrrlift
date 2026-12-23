// Unwinds the stack above it, without an exception of Rust's and without looking for a handler first: whether one is found
// depends on frames further up, which LLVM gives no unwind tables with `panic = "abort"`.
#include <unwind.h>

static struct _Unwind_Exception exception;

static _Unwind_Reason_Code go_on(int version, _Unwind_Action actions, _Unwind_Exception_Class class,
                                 struct _Unwind_Exception *thrown, struct _Unwind_Context *context, void *data) {
  (void)version, (void)actions, (void)class, (void)thrown, (void)context, (void)data;
  return _URC_NO_REASON;
}

void unwind_foreign(void) { _Unwind_ForcedUnwind(&exception, go_on, 0); }
