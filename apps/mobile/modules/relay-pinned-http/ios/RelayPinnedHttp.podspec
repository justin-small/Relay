Pod::Spec.new do |s|
  s.name           = 'RelayPinnedHttp'
  s.version        = '1.0.0'
  s.summary        = 'HTTPS that trusts one Relay certificate, by fingerprint'
  s.license        = 'UNLICENSED'
  s.author         = 'Relay'
  s.homepage       = 'https://github.com/justin-small/Relay'
  s.platforms      = { :ios => '16.4' }
  s.source         = { :git => '' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.source_files = '**/*.swift'
end
