Pod::Spec.new do |s|
  s.name           = 'DmNative'
  s.version        = '0.1.0'
  s.summary        = 'DumbMonit native module'
  s.description    = 'Pinned HTTPS, shared Keychain, APNs + Web Push keys, notification actions and widget data for the DumbMonit app.'
  s.author         = 'DumbMonit'
  s.homepage       = 'https://selfhostr.io/dumbmonit/'
  s.license        = 'MIT'
  s.platforms      = { :ios => '16.4' }
  s.swift_version  = '5.9'
  s.source         = { git: '' }
  s.static_framework = true

  s.dependency 'ExpoModulesCore'

  s.pod_target_xcconfig = {
    'DEFINES_MODULE' => 'YES',
  }

  s.source_files = '**/*.{h,m,mm,swift}'
  s.exclude_files = 'Tests/**/*'
  s.frameworks = 'UserNotifications', 'WidgetKit', 'CryptoKit', 'Security'

  # Pure parts (Web Push decryption, SPKI pin, payload): `pod lib lint` or
  # the generated Pods project runs them.
  s.test_spec 'Tests' do |test_spec|
    test_spec.source_files = 'Tests/**/*.swift'
  end
end
