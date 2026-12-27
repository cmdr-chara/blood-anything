use strict;
use warnings;
use JSON::PP;
use MIME::Base64;
use Math::BigInt;
use B;
use POSIX qw(isfinite isnan signbit);
use Scalar::Util qw(blessed);

sub unpack_value {
    my ($x) = @_;
    return [map { unpack_value($_) } @$x] if ref($x) eq "ARRAY";
    return $x unless ref($x) eq "HASH";
    my $tag = $x->{'$'} // "";
    return Math::BigInt->new($x->{v}) if $tag eq "int";
    return decode_base64($x->{v}) if $tag eq "bytes";
    if ($tag eq "float") {
        return -0.0 if $x->{v} eq "-0";
        return 0.0 + $x->{v};
    }
    die "unsupported tag for Perl" if $tag;
    return {map { $_ => unpack_value($x->{$_}) } keys %$x};
}

sub pack_value {
    my ($x) = @_;
    return [map { pack_value($_) } @$x] if ref($x) eq "ARRAY";
    if (ref($x) eq "HASH") {
        return {map { $_ => pack_value($x->{$_}) } keys %$x};
    }
    if (blessed($x) && $x->isa("Math::BigInt")) {
        return {'$' => 'int', v => "$x"};
    }
    return $x if !defined($x) || ref($x);
    my $flags = B::svref_2object(\$x)->FLAGS;
    if ($flags & B::SVf_NOK) {
        return {'$' => 'float', v => 'NaN'} if isnan($x);
        return {'$' => 'float', v => $x < 0 ? '-Infinity' : 'Infinity'} unless isfinite($x);
        return {'$' => 'float', v => '-0'} if $x == 0 && signbit($x);
    }
    if (($flags & B::SVf_IOK) && abs($x) >= 2**53) {
        return {'$' => 'int', v => "$x"};
    }
    if (($flags & B::SVf_POK) && !utf8::is_utf8($x) && $x =~ /[\x80-\xff]/) {
        return {'$' => 'bytes', v => encode_base64($x, '')};
    }
    return $x;
}

my ($file, $name, $output) = @ARGV;
my $args = unpack_value(decode_json(do { local $/; <STDIN> })->{args});
do $file;
die $@ if $@;
my $fn = main->can($name) or die "missing function";
my $value = eval { scalar $fn->(@$args) };
my $reply = $@ ? {error => {type => "PerlError", message => "$@"}} : {value => pack_value($value)};
open my $out, ">:raw", $output or die $!;
print $out encode_json($reply);
close $out or die $!;
