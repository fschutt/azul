# The notices of a sealed room (azul-room-core): the meeting service's answers and what a room says went wrong.
# Every app that uses the rooms adds this resource to its own.

azmeet-room-mismatch = The meeting server sent a room that does not match this link.
azmeet-answer-unreadable = The meeting server sent an answer this app cannot read.
azmeet-server-silent-short = The meeting server does not answer.
azmeet-room-ended = This room has ended, or the link is wrong.
azmeet-message-too-long = That message is too long for the meeting server.
azmeet-link-wrong-room = This link does not match this room. Request an updated link.
azmeet-room-not-encrypted = This room was created by an older version without end-to-end encryption, so this app cannot join it.
azmeet-room-full = This room is full.
azmeet-another-room = The meeting server returned a different room than requested.
azmeet-too-many-requests = Too many requests from this network; retrying shortly.
azmeet-server-refused = The meeting server responded with { $status }.
azmeet-server-refused-code = The meeting server responded with { $status } ({ $code }).
azmeet-room-old = This room was created by an older version without end-to-end encryption, so this app cannot open it.
azmeet-request-too-large = This request ({ $size } bytes) exceeds the meeting server's { $limit }-byte limit and was not sent.
azmeet-request-too-large-service = The meeting server rejected the request as too large (limit: { $limit } bytes).
azmeet-room-too-many-members = This room has { $members } members, exceeding the server limit of { $limit }, so a new room key cannot be created.
azmeet-room-full-limit = This room is full (limit: { $limit } members).
azmeet-service-too-old = This meeting server is too old to store keys for this app. Ask the server administrator to update it.

# Messages that did not go out, and devices a room lists but the app does not accept

azmeet-not-sent = Not sent
azmeet-not-sent-count = { $count ->
    [one] 1 message was not sent: people keep joining and leaving.
   *[other] { $count } messages were not sent: people keep joining and leaving.
 }
azmeet-not-sent-key = { $count ->
    [one] 1 message was not sent: the meeting server does not have its key.
   *[other] { $count } messages were not sent: the meeting server does not have their key.
 }
azmeet-send-again = Send again
azmeet-messages-on-their-way = { $count ->
    [one] 1 message is on its way
   *[other] { $count } messages are on their way
 }
azmeet-messages-damaged = { $count ->
    [one] 1 message could not be read
   *[other] { $count } messages could not be read
 }
azmeet-own-record-refused = Other members cannot check this device.
azmeet-own-record-missing = The meeting server does not list this device any more.
azmeet-left-out-by = These members do not accept this device: { $names }.
azmeet-register-again = Register again
azmeet-not-accepted = Not accepted
azmeet-not-accepted-signature = Signature does not match
azmeet-not-accepted-old = Registration is out of date
azmeet-not-accepted-unreadable = Registration cannot be read
azmeet-not-accepted-keys = Keys have changed
azmeet-not-accepted-not-let-in = Not let in by a member
azmeet-not-accepted-version = Other app version
