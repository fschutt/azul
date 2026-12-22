// The buttons for passkeys on the sign-in pages: a browser gives passkeys to a script only.
(() => {
  'use strict';
  const box = document.getElementById('passkey');
  if (!box) return;
  const wrong = box.querySelector('.wrong');
  const say = (text) => { wrong.textContent = text; wrong.hidden = !text; };
  const bytes = (text) => Uint8Array.from(atob(text.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));
  const text = (buffer) => btoa(String.fromCharCode(...new Uint8Array(buffer))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  const words = { 'not-allowed': box.dataset.refused, 'passkey-limit': box.dataset.limit, 'invite-old': box.dataset.old };
  const post = async (path, body) => {
    const reply = await fetch('/_azl/auth/passkey/' + path, { method: 'POST', cache: 'no-store', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
    const answer = await reply.json().catch(() => ({}));
    if (!reply.ok) throw new Error(answer.error || 'passkey-failed');
    return answer;
  };
  const make = async (start) => {
    const made = await navigator.credentials.create({ publicKey: {
      challenge: bytes(start.challenge),
      rp: { id: start.rpId, name: start.rpName },
      user: { id: bytes(start.userId), name: start.userName, displayName: start.userName },
      pubKeyCredParams: [{ type: 'public-key', alg: -7 }, { type: 'public-key', alg: -257 }],
      excludeCredentials: start.known.map((id) => ({ type: 'public-key', id: bytes(id) })),
      authenticatorSelection: { residentKey: 'required', userVerification: 'required' },
      attestation: 'none',
    } });
    const answer = made.response;
    const device = document.getElementById('device');
    const name = (device && device.value) || (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || '';
    return { id: text(made.rawId), clientData: text(answer.clientDataJSON), authData: text(answer.getAuthenticatorData()), key: text(answer.getPublicKey()), alg: answer.getPublicKeyAlgorithm(), name };
  };
  const use = async (start) => {
    const used = await navigator.credentials.get({ publicKey: { challenge: bytes(start.challenge), rpId: start.rpId, userVerification: 'required' } });
    const answer = used.response;
    return { id: text(used.rawId), clientData: text(answer.clientDataJSON), authData: text(answer.authenticatorData), signature: text(answer.signature) };
  };
  if (!window.PublicKeyCredential) {
    say(box.dataset.none);
    for (const button of box.querySelectorAll('button')) button.disabled = true;
    return;
  }
  box.addEventListener('click', async (event) => {
    const button = event.target.closest('button[data-for]');
    if (!button) return;
    say('');
    button.disabled = true;
    try {
      const kind = button.dataset.for;
      const start = await post('start', { for: kind, invite: box.dataset.invite || '' });
      const proof = await (kind === 'new' ? make(start) : use(start));
      const done = await post('finish', { ...proof, to: box.dataset.to });
      location.assign(done.to || '/');
    } catch (error) {
      // A new passkey needs a sign-in of the last minutes.
      if (error.message === 'again') { location.assign('/_azl/auth/sign-in?again=1&to=' + encodeURIComponent('/_azl/auth/account')); return; }
      say(words[error.message] || box.dataset.failed);
      button.disabled = false;
    }
  });
})();
