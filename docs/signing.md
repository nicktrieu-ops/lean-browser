# Signing the computer apps

A Mac blocks an app that Apple has not checked, and Windows warns about one without a known publisher. This page is how to
end that. The build does the signing by itself once the repository has the secrets below. Each part works alone, and
without any of them releases are built as before.

Keep the secrets out of chats, files in this repository and screenshots. Add them at
[Settings > Secrets and variables > Actions](https://github.com/nicktrieu-ops/lean-browser/settings/secrets/actions), or
with the `gh secret set` commands here, which read them from a file or ask for them.

## Mac

1. Join the [Apple Developer Program](https://developer.apple.com/programs/enroll/), which costs $99 a year. Choose the
   kind of account before you pay:

   | | Individual | Organization |
   | --- | --- | --- |
   | Signs the Mac app | Yes | Yes |
   | LeanBrowser with its VPN in the iPhone App Store | No, [rule 5.4](https://developer.apple.com/app-store/review/guidelines/#vpn-apps) takes VPN apps only from organizations | Yes, but the same rule also asks for Apple's own VPN interface, which the app does not use yet |
   | The name that people see | Your legal name | The organization's |
   | [What Apple asks for](https://developer.apple.com/help/account/membership/program-enrollment) | An Apple Account with two-factor authentication | A registered legal entity (not a sole proprietorship or a trade name), a D-U-N-S number, and a website and email address on its own domain |

   An individual account can
   [become an organization's later](https://developer.apple.com/help/account/membership/updating-your-account-information),
   on request, once there is a company with a D-U-N-S number.
2. On your Mac, open Keychain Access > Certificate Assistant > Request a Certificate From a Certificate Authority. Enter
   your email address, choose "Saved to disk", and save the file.
3. At [Certificates](https://developer.apple.com/account/resources/certificates/add), choose **Developer ID Application**,
   upload that file, download the certificate and open it, so that it goes into your keychain.
4. In Keychain Access > My Certificates, right-click "Developer ID Application: ...", choose Export, and save it as
   `certificate.p12` with a new password.
5. At [account.apple.com](https://account.apple.com), under Sign-In and Security > App-Specific Passwords, make one.
6. Add the secrets. The team ID is the code in brackets after the certificate's name.

   ```bash
   cd ~/Downloads   # where certificate.p12 is
   repo=nicktrieu-ops/lean-browser
   base64 -i certificate.p12 | gh secret set APPLE_CERTIFICATE -R $repo
   gh secret set APPLE_CERTIFICATE_PASSWORD -R $repo   # the password from step 4
   gh secret set APPLE_ID -R $repo                     # the email address of your Apple account
   gh secret set APPLE_PASSWORD -R $repo               # the password from step 5
   gh secret set APPLE_TEAM_ID -R $repo
   ```

Keep `certificate.p12` and its password somewhere safe, and delete it from Downloads.

## Windows

The build uses Microsoft's [Artifact Signing](https://learn.microsoft.com/azure/artifact-signing/quickstart). Microsoft
checks who you are first. It takes people only from the US and Canada, and organizations from those and some other
countries, which the page lists. Elsewhere, a certificate from a company such as Certum or SSL.com is the way, and the
build then needs a different `signCommand`.

New certificates have no reputation yet, so SmartScreen can still warn for a while, until enough people have installed the
app. Every version signed with the same identity adds to it.

1. Follow the quickstart: make an Artifact Signing account, pass the identity check, and make a "Public Trust"
   certificate profile.
2. Register an app in Microsoft Entra ID, make a client secret for it, and give it the role "Artifact Signing Certificate
   Profile Signer" on the account.
3. Add the secrets `AZURE_TENANT_ID`, `AZURE_CLIENT_ID` and `AZURE_CLIENT_SECRET`, and the
   [variable](https://github.com/nicktrieu-ops/lean-browser/settings/variables/actions) `AZURE_SIGNING` with the account's
   endpoint, its name and the profile's name:

   ```bash
   gh variable set AZURE_SIGNING -R nicktrieu-ops/lean-browser \
     --body "-e https://eus.codesigning.azure.net -a ACCOUNT -c PROFILE"
   ```

## Updates

An app only installs an update that is signed with this key, which is free and has nothing to do with the certificates
above. **If the key is lost, installed apps can never update themselves again**, so keep a copy of it and its password
somewhere safe, such as a password manager.

```bash
repo=nicktrieu-ops/lean-browser
npx @tauri-apps/cli signer generate -w ~/leanbrowser-update.key   # asks for a new password
gh secret set TAURI_SIGNING_PRIVATE_KEY -R $repo < ~/leanbrowser-update.key
gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD -R $repo
gh variable set UPDATE_PUBLIC_KEY -R $repo < ~/leanbrowser-update.key.pub
```

## Check it

Start the [Release workflow](https://github.com/nicktrieu-ops/lean-browser/actions/workflows/release.yml) with the next
version's tag. The step "Verify the macOS signature" fails if Apple did not accept the app. The release notes only tell
people how to get past the warnings of a system whose apps are not signed.
