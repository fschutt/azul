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
