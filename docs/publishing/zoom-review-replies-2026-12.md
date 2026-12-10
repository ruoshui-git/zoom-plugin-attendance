# Replies to Zoom's review notes (December 2026)

Zoom denied the first submission with three notes. Post each reply under its note when you
resubmit (Zoom reads replies only with a submitted update). Send them only after the ZR
changes are deployed and the rebuilt reviewer zip is published (`docs/project/PROJECT_STATE.md`).

---

## 1. Landing Page URL

> Thank you. AttendFlow Desktop is a Windows desktop app with no AttendFlow account of its
> own: the only sign-in is the user's Zoom account. We changed the Direct Landing URL to
> https://www.attendflow.org/desktop/connect/ ("From your site").
>
> - Users who have the app click **Connect with Zoom**. It opens AttendFlow Desktop and starts
>   the Zoom authorization in their browser. If they are not logged in to Zoom yet, Zoom asks
>   them to log in first, then shows the consent screen.
> - Users without the app see the download link and the install steps on the same page, then
>   click Connect with Zoom.
>
> The test plan (TC1) covers both entry points: "Sign in with Zoom" inside the app, and
> "Connect with Zoom" on the landing page.

## 2. OAuth Allow List Guidance

> Thank you. We removed every localhost/loopback entry. On both the development and the
> production tab, the OAuth redirect URL, the PKCE OAuth redirect URL and the only OAuth
> allow-list entry are now the same FQDN on our verified domain:
> https://www.attendflow.org/desktop/oauth/callback/
>
> How the desktop app receives the result: Zoom redirects to that HTTPS page. It is a static
> page that stores nothing and makes no network requests. It passes the authorization code and
> `state` to the installed app through the app's registered `org.attendflow.desktop:` URL
> protocol. The app accepts it only for its single pending sign-in, verifies `state`, and
> redeems the code itself with its PKCE (S256) code verifier. A code intercepted on the way
> cannot be redeemed without that verifier. No other domains are requested.

## 3. App Publishing: Need Production Authorization

> Thank you. The client_id in the authorization request, `_up3N0AUTXmUr5u0F74umg`, is our
> **Production public client ID**. AttendFlow Desktop is a native desktop app without a backend,
> so it cannot keep a client secret. It uses "Use Public Client OAuth" (Authorization Code +
> PKCE), and Zoom issues a separate public client ID for that.
>
> On the Production tab under App Credentials, the confidential Client ID is
> `rLac8pwZSfaYeAnIH28uDw`, and the **Public client ID** shown below the "Use public client
> OAuth" switch is `_up3N0AUTXmUr5u0F74umg`. The development tab has different IDs (public
> client ID `Bx_BshuPT3u9Z5IQNZjSdQ`), which the release build does not use.
>
> The confidential Client ID requires the client secret at the token endpoint, so a desktop
> app cannot use it. The rebuilt download uses the Production public client ID, and you can
> confirm it in the app log (`%LOCALAPPDATA%\AttendFlowDesktop\logs\app.log`, one line per
> sign-in with `client_id=`).

---

Optional for reply 3: attach the Production-tab screenshot of App Credentials with the client
secret hidden.
