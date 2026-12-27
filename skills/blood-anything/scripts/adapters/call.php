<?php
declare(strict_types=1);
namespace BloodAdapter;

function decode($x) {
    if (is_array($x)) return array_map(__NAMESPACE__ . '\decode', $x);
    if (!is_object($x)) return $x;
    if (!property_exists($x, '$')) {
        return (object)array_map(__NAMESPACE__ . '\decode', (array)$x);
    }
    switch ($x->{'$'}) {
        case 'float': return ['-0' => -0.0, 'NaN' => NAN, 'Infinity' => INF, '-Infinity' => -INF][$x->v];
        case 'int':
            if ((string)(int)$x->v !== $x->v) throw new \RangeException('integer out of range');
            return (int)$x->v;
        case 'bytes': return base64_decode($x->v, true);
        default: throw new \InvalidArgumentException('tag unsupported by PHP');
    }
}

function encode($x) {
    if (is_float($x)) {
        if (is_nan($x)) return ['$' => 'float', 'v' => 'NaN'];
        if (is_infinite($x)) return ['$' => 'float', 'v' => $x < 0 ? '-Infinity' : 'Infinity'];
        if ($x == 0 && fdiv(1, $x) < 0) return ['$' => 'float', 'v' => '-0'];
    }
    if (is_int($x) && abs($x) >= 2**53) return ['$' => 'int', 'v' => (string)$x];
    if (is_string($x) && !preg_match('//u', $x)) return ['$' => 'bytes', 'v' => base64_encode($x)];
    if ($x instanceof \stdClass) return (object)array_map(__NAMESPACE__ . '\encode', (array)$x);
    if (is_object($x)) throw new \TypeError('unrepresentable object');
    if (is_array($x)) {
        if (array_is_list($x)) return array_map(__NAMESPACE__ . '\encode', $x);
        $pairs = [];
        foreach ($x as $k => $v) $pairs[] = [encode($k), encode($v)];
        return ['$' => 'map', 'v' => $pairs];
    }
    return $x;
}

function run($source, $name, $output) {
    $args = decode(json_decode(stream_get_contents(STDIN), false, 512, JSON_THROW_ON_ERROR)->args);
    require $source;
    $fn = new \ReflectionFunction($name);
    if ($fn->getFileName() !== $source) throw new \InvalidArgumentException('expected local function');
    try {
        $value = $name(...$args);
    } catch (\Throwable $e) {
        $reply = ['error' => ['type' => get_class($e), 'message' => $e->getMessage()]];
    }
    $reply ??= ['value' => encode($value)];
    file_put_contents($output, json_encode($reply, JSON_THROW_ON_ERROR));
}
run($argv[1], $argv[2], $argv[3]);
