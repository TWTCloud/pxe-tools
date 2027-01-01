# SPDX-License-Identifier: AGPL-3.0-only
data = JSON.parse($stdin.read)
case data.fetch('action')
when 'create'
  ApplicationRecord.transaction do
    raise 'A first user already exists' if User.exists?

    account = Account.create!(
      name: data.fetch('company'),
      timezone: Accounts.normalize_timezone(data.fetch('timezone')),
      locale: data.fetch('locale')
    )
    first_name, last_name = data.fetch('name').split(' ', 2)
    account.users.create!(
      first_name: first_name, last_name: last_name.to_s, email: data.fetch('email'),
      password: data.fetch('password'), role: User::ADMIN_ROLE
    )
    account.encrypted_configs.create!([
      { key: EncryptedConfig::APP_URL_KEY, value: data.fetch('url') },
      { key: EncryptedConfig::ESIGN_CERTS_KEY, value: GenerateCertificate.call.transform_values(&:to_pem) }
    ])
    account.account_configs.create!(key: :fulltext_search, value: true) if SearchEntry.table_exists?
  end
when 'reset'
  user = User.admins.find_by!(email: data.fetch('email').downcase)
  user.update!(password: data.fetch('password'), reset_password_token: nil, reset_password_sent_at: nil,
               remember_created_at: nil)
  user.unlock_access! if user.access_locked?
else
  raise 'Unknown action'
end
