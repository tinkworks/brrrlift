// A C program that uses `no-std.rs` as a staticlib.
int no_std_run(int n);

int main(int argc, char **argv) {
  (void)argv;
  return no_std_run(argc);
}
