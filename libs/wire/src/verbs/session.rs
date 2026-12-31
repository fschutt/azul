//! The session: `hello`, `ping`, `map_get`, `price_list`, `session_refresh`. And `restore_get`, for somebody who has no space yet.

use azlin_chain::{TimeAnswer, TimeQuestion};
use azlin_contract::native::{LimitId, LimitValue, Right, Verb};
use azlin_regbase::{AccountId, ClientVersion, Features, LeaderTime, LogIndex, SmallText, SpaceId};
use azlin_seams::RestoreEpoch;

use crate::{
    bad::Bad,
    body::BodyLength,
    head::Header,
    ids::{HardwareSignature, MapMark, NodeId, Place, PricesNumber},
    limits::{HELLO_BODY_MOST, MAP_MOST, PRICES_MOST, REFRESH_ANSWER_MOST, REFRESH_BODY_MOST},
    question::{Answer, Ask},
    values::{Amount, CredentialBytes, PublicKey, Setting, Signatures, Told, Uptime},
    verbs::data::{RestoreOf, SignedRestore, Survived},
};

// ---- hello ----

words! {
    /// The system that a client runs on.
    Platform {
        1 Mac,
        2 Windows,
        3 Linux,
        4 Ios,
        5 Android,
        /// A page in a browser.
        6 Web,
        /// A program on a server, such as a copy to another place that runs at night.
        7 Server,
    }
}

words! {
    /// Who says `hello`.
    Caller {
        /// Somebody without a credential. He gets the seeds and can sign up or sign in.
        1 Stranger,
        /// A device, an app or a link with a credential. The body has it, see [`HelloBody`].
        2 Known,
    }
}

choice! {
    /// Which map of the cluster somebody has.
    #[derive(Copy)]
    HasMap {
        1 Never,
        2 Map { map: MapMark },
    }
}

header! {
    /// The first question on a connection.
    Hello {
        1 must client: ClientVersion,
        2 must platform: Platform,
        /// The features that the client can use. The node answers with those that both have.
        3 must features: Features,
        4 must map: HasMap,
        /// Whether there is a body. Without this word a body that got lost would turn a device into a stranger.
        5 must caller: Caller,
    }
}

words! {
    /// The load of a node, for a client that can choose between several.
    Load {
        1 Free,
        2 Busy,
        /// It answers `overloaded` to new uploads.
        3 Full,
    }
}

header! {
    /// What a client gets to know about the node.
    HelloAnswer {
        /// The features that both sides have. A field that belongs to another feature is refused from now on.
        1 must features: Features,
        2 must limits: NodeLimits,
        3 must map: MapMark,
        4 must load: Load,
        /// An older client than this can do nothing else here than ask for its update.
        5 must smallest: ClientVersion,
        /// How far this server has read the team log of the caller. `Unset` for somebody without an account. A device that knows a later place asks
        /// another server: this one may not have heard yet that somebody was let in, or taken out.
        6 must stand: Setting<Place>,
    }
}

header! {
    /// The limits of a node: the rows of the plan that are numbers, with the names of `LimitId::wire_name`.
    NodeLimits {
        1 must connections_per_node: Amount,
        2 must connections_per_device: Amount,
        3 must open_streams_per_connection: Amount,
        4 must bytes_in_flight_per_connection: Amount,
        5 must open_upload_sessions_per_device: Amount,
        6 must request_header: Amount,
        7 must log_append_record: Amount,
        8 must uncompacted_log_bytes_per_account: Amount,
        9 must watch_streams_per_node: Amount,
        10 must spaces_per_watch: Amount,
    }
}

impl NodeLimits {
    /// The limits that the contract gives when an operator chose no others.
    #[must_use]
    pub fn of_the_contract() -> NodeLimits {
        let of = |limit: LimitId| {
            Amount::of(match limit.default_value() {
                LimitValue::Count(number)
                | LimitValue::Bytes(number)
                | LimitValue::PathBound { max_bytes: number } => number,
                LimitValue::OnePerSpaceKind => 1,
            })
        };
        NodeLimits {
            connections_per_node: of(LimitId::ConnectionsPerNode),
            connections_per_device: of(LimitId::ConnectionsPerDevice),
            open_streams_per_connection: of(LimitId::OpenStreamsPerConnection),
            bytes_in_flight_per_connection: of(LimitId::BytesInFlightPerConnection),
            open_upload_sessions_per_device: of(LimitId::OpenUploadSessionsPerDevice),
            request_header: of(LimitId::RequestHeader),
            log_append_record: of(LimitId::LogAppendRecord),
            uncompacted_log_bytes_per_account: of(LimitId::UncompactedLogBytesPerAccount),
            watch_streams_per_node: of(LimitId::WatchStreamsPerNode),
            spaces_per_watch: of(LimitId::SpacesPerWatch),
        }
    }
}

header! {
    /// The body of a `hello` with a credential, written like a header. It is no header because a credential of suite 3 has about 12.5 KB.
    HelloBody {
        1 must credential: CredentialBytes,
        2 must proof: Proof,
    }
}

choice! {
    /// How the caller shows that the credential is his. The credential names the id of a key. The caller sends this key and signatures of it over
    /// `azlin_regbase::hello_message`, which has the exporter of this connection in it. So whoever copies a credential cannot use it.
    Proof {
        /// Not at all: a link has no key, and whoever has the link has its credential. The node refuses this for a credential that names a key.
        1 None,
        /// The key of a device or of an app, and its signatures, a classical and a post-quantum one. Both have to verify.
        2 Key { public: PublicKey, signatures: Signatures },
        /// The same, and beside them the signature of a key that lies in a chip of the device. There is no way to send this one alone.
        3 KeyAndHardware { public: PublicKey, signatures: Signatures, hardware: Hardware },
    }
}

choice! {
    /// The signature of a key that cannot leave its chip. The credential names the public key; a chip that signs in another way gets a case and a
    /// length of its own.
    #[derive(Copy)]
    Hardware {
        /// ECDSA over P-256 with SHA-256: the Secure Enclave, a TPM, StrongBox.
        1 P256 { signature: HardwareSignature },
    }
}

impl Ask for Hello {
    const VERB: Verb = Verb::Hello;
    type Answer = HelloAnswer;

    fn right(&self) -> Right {
        Right::Anybody
    }

    fn body(&self) -> BodyLength {
        match self.caller {
            Caller::Stranger => BodyLength::None,
            Caller::Known => BodyLength::UpTo(HELLO_BODY_MOST),
        }
    }
}

impl Answer for HelloAnswer {}

// ---- ping ----

header! {
    /// Is somebody there? It also keeps a connection open, and it brings the time.
    Ping {
        /// The device draws it. The signed time in the answer is over this number, so it is not one of yesterday.
        1 must nonce: TimeQuestion,
    }
}

words! {
    /// How a node is.
    Health {
        1 Good,
        /// It answers, and one of its disks or its place in the metadata group is missing.
        2 Weak,
        /// It is being emptied and takes no new packs.
        3 Leaving,
    }
}

header! {
    /// The last entry of the metadata group that a node has applied.
    LastApplied {
        1 must index: LogIndex,
        2 must time: LeaderTime,
    }
}

choice! {
    /// What a node says about itself.
    NodeSays {
        /// The answer to everybody. That a node has more to say, and to whom, is not in it.
        1 Alive,
        /// The answer to the credential of the operator.
        2 Operator {
            node: NodeId,
            map: HasMap,
            release: SmallText,
            uptime: Uptime,
            health: Health,
            last: Told<LastApplied>,
        },
    }
}

header! {
    PingAnswer {
        1 must load: Load,
        2 must says: NodeSays,
        /// The time as the metadata group signed it. Somebody without a credential gets `NotThere`: a signature for each stranger would cost more than
        /// his question. `NotKnown` says that the group did not answer this server.
        3 must time: Told<TimeAnswer>,
    }
}

impl Ask for Ping {
    const VERB: Verb = Verb::Ping;
    type Answer = PingAnswer;

    fn right(&self) -> Right {
        Right::Anybody
    }
}

impl Answer for PingAnswer {}

// ---- map_get ----

header! {
    /// Asks for the signed map of the cluster.
    MapGet {
        1 must has: HasMap,
    }
}

words! {
    /// What the body of the answer is.
    MapBody {
        /// The client has the newest map already. There is no body.
        1 Same,
        /// The signed map.
        2 Map,
        /// For a stranger and for a link: the signed list of the seeds, the servers that he can ask. He checks its signature, and the key of the node, before he
        /// sends anything secret.
        3 Seeds,
    }
}

header! {
    MapGetAnswer {
        /// The map that this node goes by.
        1 must map: MapMark,
        2 must body: MapBody,
    }
}

impl Ask for MapGet {
    const VERB: Verb = Verb::MapGet;
    type Answer = MapGetAnswer;

    fn right(&self) -> Right {
        Right::Anybody
    }
}

impl Answer for MapGetAnswer {
    fn body(&self) -> BodyLength {
        match self.body {
            MapBody::Same => BodyLength::None,
            MapBody::Map | MapBody::Seeds => BodyLength::UpTo(MAP_MOST),
        }
    }
}

// ---- price_list ----

header! {
    /// Asks what an account costs here. Everybody may ask, before he has one.
    PriceList {}
}

words! {
    /// How somebody gets an account on this cluster.
    SignUp {
        /// Whoever pays.
        1 Paid,
        /// Everybody.
        2 Free,
        /// Whoever has an invitation.
        3 Invited,
    }
}

choice! {
    #[derive(Copy)]
    PriceTable {
        /// The operator has not signed one. This is not "it costs nothing".
        1 None,
        /// The body is an `azlin_cluster_map::prices::SignedPrices`: the lists, and the word of the root key for each key that signed one.
        2 Signed { number: PricesNumber },
    }
}

header! {
    PriceListAnswer {
        /// The signed map says the same in its field `sign_up`. A client that is about to pay reads it there.
        1 must sign_up: SignUp,
        2 must list: PriceTable,
    }
}

impl Ask for PriceList {
    const VERB: Verb = Verb::PriceList;
    type Answer = PriceListAnswer;

    fn right(&self) -> Right {
        Right::Anybody
    }
}

impl Answer for PriceListAnswer {
    fn body(&self) -> BodyLength {
        match self.list {
            PriceTable::None => BodyLength::None,
            PriceTable::Signed { .. } => BodyLength::UpTo(PRICES_MOST),
        }
    }
}

// ---- session_refresh ----

header! {
    /// Asks for a new credential. The body is an `azlin_creds::RefreshRequest`: a device or an app with its key, or a person who comes back with his printed
    /// code or his contacts. Each signature is over this connection, so it is worth nothing on another one. There is no secret that changes with each
    /// question, so a lost answer locks nobody out.
    SessionRefresh {}
}

header! {
    /// The new credential, or the word that the device has asked again since: then the answer to its later question counts, and this one is thrown
    /// away. The body is an `azlin_creds::RefreshAnswerWire`. A refresh that is refused has the same body beside the status `forbidden`, see
    /// [`crate::refuse::WhyForbidden::Refresh`].
    SessionRefreshAnswer {}
}

impl Ask for SessionRefresh {
    const VERB: Verb = Verb::SessionRefresh;
    type Answer = SessionRefreshAnswer;

    fn right(&self) -> Right {
        Right::Anybody
    }

    fn body(&self) -> BodyLength {
        BodyLength::UpTo(REFRESH_BODY_MOST)
    }
}

impl Answer for SessionRefreshAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::UpTo(REFRESH_ANSWER_MOST)
    }
}

const _: () = assert!(
    HelloBody::MOST <= HELLO_BODY_MOST,
    "the parts of the body of `hello` do not fit into its limit"
);

// ---- restore_get ----

choice! {
    /// Which row a device gets beside the record: how far the team log of an account went in the copy.
    #[derive(Copy)]
    WhoseRow {
        /// The one of the own account. A stranger may ask too, and gets the record without a row.
        1 Own,
        /// The one of an account in this space: the account that has the space, or one that has or had a guest in its list of members. For any other
        /// account the answer is `forbidden`.
        ///
        /// Example: Carol of another company is a guest in "plans". After a restore Anna's device needs the row of Carol's company, and Carol's device the
        /// one of Anna's. Without it neither knows whether a key of the other one is from before the restore, and shows new files as from "somebody unknown".
        2 InSpace { space: SpaceId, account: AccountId },
    }
}

header! {
    /// Reads the signed record of a restore of the whole storage. It needs no space.
    ///
    /// Example: the storage was set back to a copy in March. Each new entry has to carry the number of that restore, and a device believes a number only with
    /// the record that the operator signed. Whoever opens an account in April has no space yet in which `object_get` could show it, and neither has somebody
    /// who comes back with the printed code.
    RestoreGet {
        /// `Unset` asks for the newest one of the whole storage. A number is one that the device has seen, for example in the signed head of a team log.
        ///
        /// A server can answer `Unset` with an old record, because nothing in it says that it is the newest one. So the device compares its number with the
        /// highest one that it has seen in a signed head, and asks another server when it is lower.
        1 must number: Setting<RestoreEpoch>,
        2 must of: WhoseRow,
    }
}

words! {
    /// Whether there is such a restore.
    ///
    /// A server that has not read as far as the others, or that cannot read its rows, says neither of the two but `retry_after`: a device that takes "there is
    /// none" for the truth writes an entry that is refused.
    RestoreFound {
        /// The body is a [`SignedRestore`].
        1 Here,
        /// The whole storage was never set back, or not with this number. It is the same answer for a number that belongs to the restore of one space: the
        /// record of that one names the space.
        ///
        /// It is only the word of this server. For a number out of a signed head it is not true, and the device asks another server.
        2 NotThere,
    }
}

header! {
    RestoreGetAnswer {
        1 must found: RestoreFound,
    }
}

impl RestoreGet {
    /// Whether this record belongs to the question. It says nothing about the signatures and the proofs, `azlin_chain::verify_record` looks at them.
    ///
    /// The record shows at most one row: the one of the team log of the account that the question names. For [`WhoseRow::Own`] that is `asker`, the account
    /// whose credential the device showed with the question, and `None` when it showed none. There is no row for a stranger, and none for an account that the
    /// copy did not have yet. A row that is missing for another reason looks the same, so the device asks another server before it believes that.
    ///
    /// # Errors
    ///
    /// The record is about one space, it has another number than the question, or it shows a row that nobody asked for.
    pub fn check_record(
        &self,
        record: &SignedRestore,
        asker: Option<AccountId>,
    ) -> Result<(), Bad> {
        match record.of {
            RestoreOf::Storage => {}
            RestoreOf::Space { .. } => return Err(Bad::NotAllowed { field: "of" }),
        }
        match self.number {
            Setting::Is(asked) if asked != record.number => {
                return Err(Bad::NotAllowed { field: "number" })
            }
            Setting::Is(_) | Setting::Unset => {}
        }
        let wanted = match self.of {
            WhoseRow::Own => asker,
            WhoseRow::InSpace { account, .. } => Some(account),
        };
        match record.shown.as_slice() {
            [] => Ok(()),
            [one] => match one.row {
                Survived::TeamLog { account, .. } if Some(account) == wanted => Ok(()),
                Survived::TeamLog { .. }
                | Survived::SpaceChain { .. }
                | Survived::SpaceLog { .. }
                | Survived::EmptyLog { .. } => Err(Bad::NotAllowed { field: "shown" }),
            },
            _ => Err(Bad::NotAllowed { field: "shown" }),
        }
    }
}

impl Ask for RestoreGet {
    const VERB: Verb = Verb::RestoreGet;
    type Answer = RestoreGetAnswer;

    /// Whoever asks learns two things. That there was a restore stands in every signed head, so the people of the storage know it already. And the record
    /// says how many rows it has, that is how many logs the storage had on that day: about two for each space and one for each account. The number is
    /// signed, so it cannot be left out for a stranger. The hashes in it tell him nothing.
    ///
    /// The row of another account is for whoever reads in the space. The entries of its list of members name places in the log of that account already. The
    /// row tells one number more: how long that log was on the day of the copy. Example: the list names place 25 in the log of Carol's company, and the row
    /// says 900. That holds too for an account whose guests left the space long ago. It is a count, and it names nobody.
    fn right(&self) -> Right {
        match self.of {
            WhoseRow::Own => Right::Anybody,
            WhoseRow::InSpace { .. } => Right::Read,
        }
    }

    fn check(&self) -> Result<(), Bad> {
        if self.number == Setting::Is(RestoreEpoch::ZERO) {
            // 0 says that there was no restore, so it has no record
            return Err(Bad::NotAllowed { field: "number" });
        }
        Ok(())
    }
}

impl Answer for RestoreGetAnswer {
    fn body(&self) -> BodyLength {
        match self.found {
            RestoreFound::Here => BodyLength::UpTo(SignedRestore::MOST),
            RestoreFound::NotThere => BodyLength::None,
        }
    }
}
