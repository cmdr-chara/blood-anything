require 'json'
require 'base64'

class WireMap < Hash
end

def wire_decode(x)
  case x
  when Array then x.map { |v| wire_decode(v) }
  when Hash
    case x['$']
    when 'int' then Integer(x['v'])
    when 'float'
      {'NaN' => Float::NAN, 'Infinity' => Float::INFINITY,
       '-Infinity' => -Float::INFINITY, '-0' => -0.0}.fetch(x['v'])
    when 'bytes' then Base64.strict_decode64(x['v'])
    when 'map' then WireMap[x['v'].map { |k, v| [wire_decode(k), wire_decode(v)] }]
    else x.transform_values { |v| wire_decode(v) }
    end
  else x
  end
end

def wire_encode(x)
  case x
  when Float
    return {'$' => 'float', 'v' => x.to_s} unless x.finite?
    return {'$' => 'float', 'v' => '-0'} if x.zero? && (1.0 / x).negative?
  when Integer
    return {'$' => 'int', 'v' => x.to_s} if x.abs >= 2**53
  when String
    return {'$' => 'bytes', 'v' => Base64.strict_encode64(x)} if x.encoding == Encoding::BINARY
  when Array then return x.map { |v| wire_encode(v) }
  when Hash
    if x.is_a?(WireMap) || x.key?('$') || !x.keys.all? { |k| k.is_a?(String) }
      return {'$' => 'map', 'v' => x.map { |k,v| [wire_encode(k), wire_encode(v)] }}
    end
    return x.transform_values { |v| wire_encode(v) }
  when nil, true, false
  else raise TypeError, 'unrepresentable result'
  end
  x
end

source, name, output = ARGV
args = wire_decode(JSON.parse(STDIN.read).fetch('args'))
load source
fn = method(name)
location = fn.source_location&.first
raise 'expected a local method' unless location && File.identical?(location, source)
begin
  value = fn.call(*args)
rescue StandardError => e
  reply = {error: {type: e.class.name, message: e.message}}
else
  reply = {value: wire_encode(value)}
end
File.write(output, JSON.generate(reply))
