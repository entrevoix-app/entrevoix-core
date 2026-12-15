#!/usr/bin/perl -0pi
# shortcut: uniffi 0.32.2's async callback helpers capture non-Sendable closures in `Task {}`,
# which Swift 6.2/6.3 reject. Each closure crosses in an @unchecked Sendable box instead.
# 0.33 fixes it upstream; drop this patch when uniffi-bindgen-cs supports 0.33.
use strict;
use warnings;

sub boxed {
    my @names = @_;
    my $box = join(', ', map { "${_}Box = UniffiUncheckedSendable(value: $_)" } @names);
    my $unbox = join(', ', map { "$_ = ${_}Box.value" } @names);
    return ("    let $box\n", "        let $unbox\n");
}

my ($box1, $unbox1) = boxed(qw(makeCall handleSuccess handleError));
s/(private func uniffiTraitInterfaceCallAsync<T>\(.*?\n\) \{\n)(    let task = Task \{\n)/$1$box1$2$unbox1/s;
my ($box2, $unbox2) = boxed(qw(makeCall handleSuccess handleError lowerError));
s/(private func uniffiTraitInterfaceCallAsyncWithError<T, E>\(.*?\n\) \{\n)(    let task = Task \{\n)/$1$box2$2$unbox2/s;
s/\z/\n\/\/ Added by scripts\/patch-swift-bindings.pl.\nfileprivate struct UniffiUncheckedSendable<Value>: \@unchecked Sendable {\n    let value: Value\n}\n/;
