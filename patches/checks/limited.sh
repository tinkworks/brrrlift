# Sourced by the checks that run a debugger. macOS has no `timeout`, and a debugger that is stopped alone leaves its
# debugserver and the program running.

# After <seconds> this stops the command and every process under it, and exits 124.
limited() { # <seconds> <command...>
  perl -e '
    my $limit = shift;
    my $child = fork // die "fork: $!\n";
    if (!$child) { exec @ARGV or die "$ARGV[0]: $!\n" }
    $SIG{ALRM} = sub {
      my %under;
      for (`ps -axo pid=,ppid=`) { my ($pid, $parent) = split; push @{$under{$parent}}, $pid }
      my @all = ($child);
      for (my $i = 0; $i < @all; $i++) { push @all, @{$under{$all[$i]} // []} }
      kill "KILL", @all;
      exit 124;
    };
    alarm $limit;
    waitpid $child, 0;
    exit($? & 127 ? 128 + ($? & 127) : $? >> 8);
  ' "$@"
}
