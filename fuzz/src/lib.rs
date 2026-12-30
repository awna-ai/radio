use radio_link::{
    code::JoinCode,
    computer_record::ComputerRecord,
    fleet::{self, FleetRecord},
    frame as framing,
    membership::{JoinAnswer, SignedRecord},
    topic::{TOPIC_MESSAGE_MAX, TopicMessage},
    wire::{Answer, JoinRequest, Request},
};
use std::sync::OnceLock;

fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("the in-memory runtime builds")
    })
}

pub fn frame(data: &[u8]) -> u32 {
    runtime().block_on(async {
        macro_rules! decode {
            ($kind:ty, $cap:expr) => {{
                if let Ok(value) = framing::read::<$kind, _>(&mut &data[..], $cap).await {
                    let mut encoded = Vec::new();
                    let length = serde_json::to_vec(&value)
                        .expect("a decoded frame serializes")
                        .len();
                    let written = framing::write(&mut encoded, &value, $cap).await;
                    if length > $cap {
                        assert_eq!(written, Err("the frame is too large"));
                        assert!(encoded.is_empty());
                    } else {
                        written.expect("a decoded frame within the cap writes again");
                        let decoded = framing::read::<$kind, _>(&mut &encoded[..], $cap)
                            .await
                            .expect("a written frame reads again");
                        assert!(decoded == value);
                    }
                    Some(value)
                } else {
                    None
                }
            }};
        }
        let mut checked = 0;
        if let Some(request) = decode!(Request, framing::CONTROL_CAP) {
            checked += u32::from(match request {
                Request::File { name, size, .. } => {
                    radio_link::wire::file_name(&name) && size <= radio_link::wire::FILE_CAP
                }
                Request::Computer { record } => record.verify().is_ok(),
                Request::Record { record } => record.verify().is_ok(),
                Request::WorkTogether { record } => record.verify().is_ok(),
                Request::Network { record } => record.verify().is_ok(),
                // The link resets ids other than 64 lowercase hex digits.
                // wire::hex64 is crate-private, so count any decoded network id.
                Request::NetworkVersion { .. } => true,
                Request::Moderation { record } => record.verify().is_ok(),
                Request::ModerationAfter { .. } => true,
                Request::Participant { record } => record.verify().is_ok(),
                Request::ParticipantsAfter { .. } => true,
                Request::LinkAsk { ask } => ask.verify().is_ok(),
                Request::LinkedCopy { copy } => copy.verify().is_ok(),
                Request::MemberCards { cards } => cards.iter().all(|card| card.verify().is_ok()),
                Request::LinkedNames { records } => records.iter().all(|it| it.verify().is_ok()),
                // As for a network id above: the link resets a malformed one.
                Request::LinkAskBack { .. }
                | Request::Linked { .. }
                | Request::MemberCardsFor { .. } => true,
                Request::RoomSecret { secret } => radio_link::wire::valid_room_secret(&secret),
                Request::SharedModeration { moderation } => {
                    radio_link::wire::valid_shared_moderation(&moderation)
                        && moderation
                            .records
                            .iter()
                            .all(|record| record.verify().is_ok())
                }
                Request::RoomCheck { check } => radio_link::wire::valid_room_check(&check),
                Request::Lifted { message } => radio_link::wire::valid_lifted_message(&message),
                Request::CatchUp { .. } => true,
                Request::CatchUpEntries { buckets, .. } => {
                    radio_link::catch_up::valid_buckets(&buckets)
                }
                Request::CatchUpRecords { wanted } => radio_link::catch_up::valid_wanted(&wanted),
                Request::Fetch { key } => key.parse::<radio_link::EndpointId>().is_ok(),
                Request::RoomPush { push } => {
                    radio_link::wire::valid_room_push(&push)
                        || radio_link::wire::valid_network_push(&push)
                }
                Request::Room { post } => radio_link::wire::valid_room_post(&post),
                Request::RoomStatus { edit } => radio_link::wire::valid_room_status_edit(&edit),
                Request::Hello { .. } | Request::App { .. } | Request::Heartbeat {} => true,
            });
        }
        // A catch-up answer is read up to the larger cap.
        if let Some(answer) = decode!(Answer, framing::RECORD_CAP) {
            checked += u32::from(match answer {
                Answer::Computer { record } => record.verify().is_ok(),
                Answer::Network { record, recovery } => {
                    record.verify().is_ok()
                        && recovery.is_none_or(|recovery| recovery.verify().is_ok())
                }
                Answer::CatchUp { differing } => radio_link::catch_up::valid_differing(&differing),
                Answer::CatchUpEntries { entries } => {
                    let all: Vec<u8> = (0..radio_link::catch_up::BUCKETS as u8).collect();
                    radio_link::catch_up::valid_page(&entries, &all, None)
                }
                Answer::CatchUpRecords { reply } => {
                    reply
                        .membership
                        .iter()
                        .all(|record| record.verify().is_ok())
                        && reply.computers.iter().all(|record| record.verify().is_ok())
                }
                Answer::Moderation { page } => {
                    page.records.iter().all(|record| record.verify().is_ok())
                }
                Answer::Participants { page } => {
                    page.records.iter().all(|record| record.verify().is_ok())
                }
                Answer::LinkedCopy { copy } => copy.verify().is_ok(),
                Answer::MemberCards { cards } => cards.iter().all(|card| card.verify().is_ok()),
                Answer::LinkedOlder {}
                | Answer::RoomCheck { .. }
                | Answer::Reply { .. }
                | Answer::Refused { .. }
                | Answer::Hello { .. }
                | Answer::Cached { .. }
                | Answer::Posted { .. }
                | Answer::Ok => true,
            });
        }
        if let Some(request) = decode!(JoinRequest, framing::CONTROL_CAP) {
            checked += u32::from(JoinCode::parse(&request.code).is_ok());
        }
        if let Some(answer) = decode!(JoinAnswer, framing::RECORD_CAP) {
            checked += u32::from(fleet::accept(None, &answer.fleet).is_ok());
            for record in answer.records {
                checked += u32::from(record.verify().is_ok());
            }
        }
        checked
    })
}

pub fn records(data: &[u8]) -> u32 {
    macro_rules! check {
        ($kind:ty) => {{
            if let Ok(record) = serde_json::from_slice::<$kind>(data) {
                if record.verify().is_ok() {
                    let encoded = serde_json::to_vec(&record).expect("a record serializes");
                    let decoded = serde_json::from_slice::<$kind>(&encoded)
                        .expect("a serialized record decodes");
                    assert!(decoded == record);
                    assert!(decoded.verify().is_ok());
                    1
                } else {
                    0
                }
            } else {
                0
            }
        }};
    }
    let topic = match TopicMessage::decode(data) {
        Ok(message) => {
            let encoded = message.encode().expect("a decoded topic message encodes");
            if encoded.len() > TOPIC_MESSAGE_MAX {
                assert!(TopicMessage::decode(&encoded) == Err("the topic message is too large"));
            } else {
                assert!(TopicMessage::decode(&encoded) == Ok(message));
            }
            1
        }
        Err(_) => 0,
    };
    check!(ComputerRecord)
        + check!(SignedRecord)
        + check!(FleetRecord)
        + check!(radio_link::work_together::WorkTogetherRecord)
        + check!(radio_link::moderation::ModerationRecord)
        + check!(radio_link::participant::NameRecord)
        + check!(radio_link::participant::VouchRecord)
        + check!(radio_link::link_ask::LinkAsk)
        + check!(radio_link::link_ask::LinkedCopy)
        + check!(radio_link::member_card::MemberCard)
        + topic
}

pub fn join_code(data: &[u8]) -> u32 {
    let Ok(text) = std::str::from_utf8(data) else {
        return 0;
    };
    let Ok(code) = JoinCode::parse(text) else {
        return 0;
    };
    let decoded = JoinCode::parse(&code.encode()).expect("an encoded code parses");
    assert!(decoded == code);
    1
}

pub fn network_code(data: &[u8]) -> u32 {
    let Ok(text) = std::str::from_utf8(data) else {
        return 0;
    };
    let Ok(code) = radio_link::code::NetworkCode::parse(text) else {
        return 0;
    };
    let decoded =
        radio_link::code::NetworkCode::parse(&code.encode()).expect("an encoded code parses");
    assert!(decoded == code);
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use radio_link::{
        SecretKey, catch_up,
        code::{Hints, JoinCode},
        computer_record::{self, ComputerBody},
        fleet,
        link_ask::{LinkAsk, LinkAskBody, LinkedCopy, sign_ask},
        member_card::{MemberCard, sign_card},
        membership::{self, JoinAnswer, RecordBody},
        moderation::{self, Act, ModerationBody},
        participant::{self, NameBody, Record, VouchBody},
        wire::{Answer, Hello, JoinRequest, Protocol, Request, RoomPost},
        work_together::{self, WorkTogetherBody},
    };
    use std::collections::BTreeMap;

    fn node() -> SecretKey {
        SecretKey::from_bytes(&[1; 32])
    }
    fn computer() -> computer_record::ComputerRecord {
        let node = node();
        computer_record::sign(
            ComputerBody {
                fleet: "ab".repeat(32),
                key: node.public().to_string(),
                version: 1,
                name: "garden".into(),
                roles: vec![],
                addrs: vec![],
                apps: BTreeMap::new(),
            },
            &node,
        )
    }
    fn listed() -> catch_up::Entry {
        let key = node().public().to_string();
        catch_up::Entry {
            membership: Some(catch_up::Membership::Removed {
                signer: key.clone(),
                counter: 1,
            }),
            key,
            version: 0,
            sections: false,
        }
    }
    fn work_together() -> radio_link::work_together::WorkTogetherRecord {
        work_together::sign(
            WorkTogetherBody {
                network: "ab".repeat(32),
                key: node().public().to_string(),
                version: 1,
                on: true,
                members: "cd".repeat(32),
            },
            &node(),
        )
    }
    fn linked() -> LinkedCopy {
        LinkedCopy {
            record: fleet::found(&node(), "garden").unwrap().0,
            ended: None,
        }
    }
    fn link_ask() -> LinkAsk {
        let body = LinkAskBody {
            from: node().public().to_string(),
            to: "ab".repeat(32),
            record: linked().record,
        };
        sign_ask(body, &node())
    }
    fn card() -> MemberCard {
        sign_card(
            linked().entry(),
            node().public().to_string(),
            1_900_000_000.0,
            &node(),
        )
    }
    fn hide() -> moderation::ModerationRecord {
        let key = node().public().to_string();
        moderation::sign(
            ModerationBody {
                network: "ab".repeat(32),
                signer: key.clone(),
                nonce: "cd".repeat(16),
                act: Act::Hide {
                    room: moderation::room_name("", &"ab".repeat(32), &key, "lobby"),
                    seq: 1,
                    message: "ef".repeat(32),
                },
            },
            &node(),
        )
    }
    fn named() -> participant::NameRecord {
        participant::sign_name(
            NameBody {
                network: "ab".repeat(32),
                key: node().public().to_string(),
                name: "Wren".into(),
                version: 1,
            },
            &node(),
        )
    }
    fn vouched() -> participant::VouchRecord {
        participant::sign_vouch(
            VouchBody {
                network: "ab".repeat(32),
                signer: node().public().to_string(),
                subject: SecretKey::from_bytes(&[2; 32]).public().to_string(),
                name: Some("Birch".into()),
                version: 1,
            },
            &node(),
        )
    }
    fn code() -> JoinCode {
        JoinCode::new("ab".repeat(32), node().public(), Hints::default()).unwrap()
    }
    fn hello() -> Hello {
        Hello {
            protocol: Protocol { major: 1, minor: 2 },
            fleet: "ab".repeat(32),
            sha: "cd".repeat(32),
            arch: "aarch64".into(),
            name: "garden".into(),
        }
    }
    fn room_post() -> RoomPost {
        RoomPost {
            room: "lobby".into(),
            id: "0123456789abcdef0123456789abcdef".into(),
            author_kind: "person".into(),
            author: "garden".into(),
            body: "hello".into(),
            sent: 1,
            at: 1,
            quote: Some("{}".into()),
        }
    }
    fn framed(json: Vec<u8>) -> Vec<u8> {
        let mut bytes = (json.len() as u32).to_be_bytes().to_vec();
        bytes.extend(json);
        bytes
    }
    #[test]
    fn frame_checks_valid_inputs() {
        for json in [
            serde_json::to_vec(&Request::Computer { record: computer() }).unwrap(),
            serde_json::to_vec(&Request::WorkTogether {
                record: work_together(),
            })
            .unwrap(),
            serde_json::to_vec(&Request::Hello { hello: hello() }).unwrap(),
            serde_json::to_vec(&Request::Heartbeat {}).unwrap(),
            serde_json::to_vec(&Request::Fetch {
                key: node().public().to_string(),
            })
            .unwrap(),
            serde_json::to_vec(&Request::Room { post: room_post() }).unwrap(),
            serde_json::to_vec(&Request::NetworkVersion {
                network: "ab".repeat(32),
                version: 1,
                epoch: Some(1),
            })
            .unwrap(),
            serde_json::to_vec(&Request::RoomStatus {
                edit: radio_link::wire::RoomStatusEdit {
                    room: "garden".into(),
                    id: "a".repeat(32),
                    author_kind: "helper".into(),
                    author: "a member".into(),
                    key: "work".into(),
                    line: Some("Ready".into()),
                    expires: None,
                    sent: 0,
                    at: 0,
                },
            })
            .unwrap(),
            serde_json::to_vec(&Request::CatchUp {
                digest: Box::new(catch_up::Digest::of(&[listed()])),
            })
            .unwrap(),
            serde_json::to_vec(&Request::CatchUpEntries {
                buckets: vec![0, 15],
                after: Some(listed().key),
            })
            .unwrap(),
            serde_json::to_vec(&Request::CatchUpRecords {
                wanted: vec![catch_up::Wanted {
                    key: listed().key,
                    introduction: true,
                    removal: false,
                    record: true,
                }],
            })
            .unwrap(),
            serde_json::to_vec(&Answer::CatchUp {
                differing: vec![catch_up::Differing {
                    bucket: 15,
                    count: 1,
                }],
            })
            .unwrap(),
            serde_json::to_vec(&Answer::CatchUpEntries {
                entries: vec![listed()],
            })
            .unwrap(),
            serde_json::to_vec(&Answer::CatchUpRecords {
                reply: catch_up::Reply {
                    membership: vec![],
                    computers: vec![computer()],
                },
            })
            .unwrap(),
            serde_json::to_vec(&Request::Moderation { record: hide() }).unwrap(),
            serde_json::to_vec(&Request::Moderation {
                record: moderation::sign(
                    ModerationBody {
                        act: Act::Mute {
                            room: moderation::room_name(
                                "",
                                &"ab".repeat(32),
                                &node().public().to_string(),
                                "garden-1",
                            ),
                            subject: node().public().to_string(),
                            after: i64::MAX as u64,
                        },
                        ..hide().body
                    },
                    &node(),
                ),
            })
            .unwrap(),
            serde_json::to_vec(&Request::Moderation {
                record: moderation::sign(
                    ModerationBody {
                        act: Act::MuteLinked {
                            room: "ab".repeat(32),
                            subject: "cd".repeat(32),
                            after: 7,
                        },
                        ..hide().body
                    },
                    &node(),
                ),
            })
            .unwrap(),
            serde_json::to_vec(&Request::ModerationAfter {
                after: 7,
                linked_mutes: true,
            })
            .unwrap(),
            serde_json::to_vec(&Request::Participant {
                record: Record::Name(named()),
            })
            .unwrap(),
            serde_json::to_vec(&Request::Participant {
                record: Record::Vouch(vouched()),
            })
            .unwrap(),
            serde_json::to_vec(&Request::ParticipantsAfter { after: 7 }).unwrap(),
            serde_json::to_vec(&Answer::Participants {
                page: participant::Page {
                    records: vec![Record::Name(named()), Record::Vouch(vouched())],
                    through: 7,
                    more: true,
                },
            })
            .unwrap(),
            serde_json::to_vec(&Request::LinkAsk {
                ask: Box::new(link_ask()),
            })
            .unwrap(),
            serde_json::to_vec(&Request::LinkAskBack {
                network: "ab".repeat(32),
            })
            .unwrap(),
            serde_json::to_vec(&Request::Linked {
                entry: linked().entry(),
                place: Some(linked().place()),
            })
            .unwrap(),
            serde_json::to_vec(&Request::LinkedCopy {
                copy: Box::new(linked()),
            })
            .unwrap(),
            serde_json::to_vec(&Answer::LinkedCopy {
                copy: Box::new(linked()),
            })
            .unwrap(),
            serde_json::to_vec(&Answer::LinkedOlder {}).unwrap(),
            serde_json::to_vec(&Request::MemberCardsFor {
                keys: vec![node().public().to_string()],
            })
            .unwrap(),
            serde_json::to_vec(&Request::MemberCards {
                cards: vec![card()],
            })
            .unwrap(),
            serde_json::to_vec(&Request::LinkedNames {
                records: vec![Record::Name(named()), Record::Vouch(vouched())],
            })
            .unwrap(),
            serde_json::to_vec(&Answer::MemberCards {
                cards: vec![card()],
            })
            .unwrap(),
            serde_json::to_vec(&Request::Lifted {
                message: radio_link::wire::LiftedMessage {
                    room: "garden-1".into(),
                    seq: 7,
                    author_kind: "helper".into(),
                    author: "wren".into(),
                    body: "hello".into(),
                    quote: Some("{}".into()),
                },
            })
            .unwrap(),
            serde_json::to_vec(&Request::RoomCheck {
                check: radio_link::wire::RoomCheck {
                    room: "garden-1".into(),
                    home: "ab".repeat(32),
                    proof: radio_link::wire::Proof("ef".repeat(32)),
                },
            })
            .unwrap(),
            serde_json::to_vec(&Request::RoomSecret {
                secret: radio_link::wire::RoomSecret {
                    room: "garden-1".into(),
                    secret: "ef".repeat(32),
                    removed: vec![1],
                },
            })
            .unwrap(),
            serde_json::to_vec(&Answer::Moderation {
                page: moderation::Page {
                    records: vec![hide()],
                    through: 7,
                    more: true,
                },
            })
            .unwrap(),
            serde_json::to_vec(&Answer::RoomCheck {
                proof: radio_link::wire::Proof("ef".repeat(32)),
            })
            .unwrap(),
            serde_json::to_vec(&Answer::Ok).unwrap(),
            serde_json::to_vec(&Answer::Posted { seq: 1 }).unwrap(),
            serde_json::to_vec(&Answer::Computer { record: computer() }).unwrap(),
            serde_json::to_vec(&Answer::Network {
                record: fleet::found(&node(), "garden").unwrap().0,
                recovery: Some(Box::new(fleet::found(&node(), "garden").unwrap().0)),
            })
            .unwrap(),
            serde_json::to_vec(&JoinRequest {
                code: code().encode(),
                chosen: Some(
                    radio_link::participant::own_name(&node(), &"ab".repeat(32), "birch", 1.0)
                        .unwrap(),
                ),
                consent: String::new(),
                name: "birch".into(),
                addrs: vec![],
            })
            .unwrap(),
            serde_json::to_vec(&JoinAnswer {
                fleet: fleet::found(&node(), "garden").unwrap().0,
                computers: vec![],
                removed: vec![],
                records: vec![computer()],
                chunks: 0,
            })
            .unwrap(),
        ] {
            assert!(frame(&framed(json)) >= 1);
        }
    }
    #[test]
    fn room_push_and_cached_frames_are_checked() {
        let home = "ab".repeat(32);
        for value in [
            serde_json::json!({"type":"room_push","push":{
                "room":"lobby","title":"A shared room","created":1,
                "after":0,"from_start":true,"messages":[{
                    "seq":1,"kind":"post","author_host":"garden",
                    "author_kind":"human","author":"a member","body":"hello",
                    "sent_at":1,"delivered_at":null
                }],"status":[],"at":1
            }}),
            serde_json::json!({"type":"room_push","push":{
                "room":"lobby","title":"A shared room","created":1,
                "after":0,"from_start":true,"messages":[{
                    "seq":1,"kind":"post","author_host":home,
                    "author_kind":"helper","author":"a member","body":"hello",
                    "sent_at":1,"delivered_at":null
                }],"status":[],"at":1,
                "participants":{"after":0,"keys":[home]}
            }}),
            serde_json::json!({"type":"cached","through":1}),
        ] {
            assert_eq!(
                frame(&framed(serde_json::to_vec(&value).unwrap())),
                1,
                "room push and cached frames pass a valid-frame check"
            );
        }
    }

    #[test]
    fn a_fetch_with_a_bad_key_is_decoded_but_not_checked() {
        assert_eq!(
            frame(&framed(
                serde_json::to_vec(&Request::Fetch {
                    key: "garden".into(),
                })
                .unwrap()
            )),
            0
        );
    }
    #[test]
    fn a_room_post_with_a_bad_room_is_decoded_but_not_checked() {
        assert_eq!(
            frame(&framed(
                serde_json::to_vec(&Request::Room {
                    post: RoomPost {
                        room: "a room".into(),
                        ..room_post()
                    },
                })
                .unwrap()
            )),
            0
        );
    }
    #[test]
    fn a_frame_that_grows_on_rewrite_is_not_a_crash() {
        let json = r#"{"code":"garden","consent":"","name":"birch","addrs":["[::ffff:a:a]:1","[1:2:3:4:5:6::8]:1"]}"#;
        let padding = "a".repeat(framing::CONTROL_CAP - json.len());
        let json = json.replace(r#""consent":"""#, &format!(r#""consent":"{padding}""#));
        let request: JoinRequest = serde_json::from_str(&json).unwrap();
        assert!(json.len() <= framing::CONTROL_CAP);
        assert!(serde_json::to_vec(&request).unwrap().len() > framing::CONTROL_CAP);
        assert_eq!(frame(&framed(json.into_bytes())), 0);
    }
    #[test]
    fn records_checks_each_valid_kind() {
        let node = node();
        let newcomer = SecretKey::from_bytes(&[2; 32]);
        let fleet_id = "ab".repeat(32);
        let addrs = vec!["127.0.0.1:7000".parse().unwrap()];
        let introduction = membership::sign(
            RecordBody::Introduction {
                fleet: fleet_id.clone(),
                inviter: node.public().to_string(),
                counter: 1,
                newcomer: newcomer.public().to_string(),
                name: "birch".into(),
                consent: membership::consent(
                    &newcomer,
                    &fleet_id,
                    &node.public().to_string(),
                    "birch",
                    &addrs,
                ),
                addrs,
            },
            &node,
        );
        let removal = membership::sign(
            RecordBody::Removal {
                fleet: fleet_id,
                signer: node.public().to_string(),
                counter: 2,
                subject: newcomer.public().to_string(),
            },
            &node,
        );
        let (found, recovery) = fleet::found(&node, "garden").unwrap();
        let recovered = fleet::sign(found.body.clone(), fleet::Signer::Recovery, &recovery);
        for json in [
            serde_json::to_vec(&computer()).unwrap(),
            serde_json::to_vec(&work_together()).unwrap(),
            serde_json::to_vec(&named()).unwrap(),
            serde_json::to_vec(&vouched()).unwrap(),
            serde_json::to_vec(&link_ask()).unwrap(),
            serde_json::to_vec(&linked()).unwrap(),
            serde_json::to_vec(&card()).unwrap(),
            serde_json::to_vec(&introduction).unwrap(),
            serde_json::to_vec(&removal).unwrap(),
            serde_json::to_vec(&found).unwrap(),
            serde_json::to_vec(&recovered).unwrap(),
            TopicMessage::Record(introduction.clone()).encode().unwrap(),
            TopicMessage::Announcement(radio_link::topic::announce(&computer(), &node))
                .encode()
                .unwrap(),
        ] {
            assert!(records(&json) >= 1);
        }
    }
    #[test]
    fn a_topic_message_that_grows_on_rewrite_is_not_a_crash() {
        let key = "ab".repeat(32);
        let json = format!(
            r#"{{"body":{{"kind":"introduction","fleet":"{key}","inviter":"{key}","counter":1,"newcomer":"{key}","name":"birch","addrs":["[::ffff:a:a]:1","[1:2:3:4:5:6::8]:1"],"consent":""}},"signature":""}}"#
        );
        let padding = "a".repeat(TOPIC_MESSAGE_MAX - 1 - json.len());
        let json = json.replace(r#""consent":"""#, &format!(r#""consent":"{padding}""#));
        let mut bytes = vec![radio_link::topic::TAG_RECORD];
        bytes.extend(json.as_bytes());
        assert_eq!(bytes.len(), TOPIC_MESSAGE_MAX);
        let message = TopicMessage::decode(&bytes).unwrap();
        assert!(message.encode().unwrap().len() > TOPIC_MESSAGE_MAX);
        assert_eq!(records(&bytes), 1);
    }
    #[test]
    fn join_code_checks_valid_input() {
        assert!(join_code(code().encode().as_bytes()) >= 1);
    }
    #[test]
    fn network_code_checks_valid_and_invalid_inputs() {
        let network = radio_link::code::NetworkCode {
            network: "ab".repeat(32),
            inviter: node().public(),
            secret: [7; 32],
            hints: radio_link::code::NetworkHints::default(),
        };
        assert_eq!(network_code(network.encode().as_bytes()), 1);
        for data in [
            vec![],
            vec![255],
            b"garbage".to_vec(),
            code().encode().into_bytes(),
        ] {
            assert_eq!(network_code(&data), 0);
        }
    }
    #[test]
    fn network_frames_count_only_verified_records() {
        let (mut record, _) = fleet::found(&node(), "garden").unwrap();
        let encoded = |record| framed(serde_json::to_vec(&Request::Network { record }).unwrap());
        // A network request and a network answer share one encoding, so a verified record counts
        // once as each.
        assert_eq!(frame(&encoded(record.clone())), 2);
        record.body.version += 1;
        assert_eq!(frame(&encoded(record)), 0);
    }
    #[test]
    fn decoded_values_with_failed_checks_do_not_count() {
        let mut record = computer();
        record.body.version += 1;
        assert_eq!(records(&serde_json::to_vec(&record).unwrap()), 0);
        assert_eq!(
            frame(&framed(
                serde_json::to_vec(&Request::Computer {
                    record: record.clone()
                })
                .unwrap()
            )),
            0
        );
        assert_eq!(
            frame(&framed(
                serde_json::to_vec(&JoinRequest {
                    code: "garbage".into(),
                    chosen: None,
                    consent: String::new(),
                    name: "birch".into(),
                    addrs: vec![]
                })
                .unwrap()
            )),
            0
        );
        let mut answer = JoinAnswer {
            fleet: fleet::found(&node(), "garden").unwrap().0,
            computers: vec![],
            removed: vec![],
            records: vec![record],
            chunks: 0,
        };
        assert_eq!(frame(&framed(serde_json::to_vec(&answer).unwrap())), 1);
        answer.fleet.body.version += 1;
        assert_eq!(frame(&framed(serde_json::to_vec(&answer).unwrap())), 0);
    }
    #[test]
    fn invalid_inputs_pass_no_checks() {
        for data in [
            vec![],
            b"garbage".to_vec(),
            ((radio_link::frame::RECORD_CAP + 1) as u32)
                .to_be_bytes()
                .to_vec(),
        ] {
            assert_eq!(frame(&data), 0);
            assert_eq!(records(&data), 0);
            assert_eq!(join_code(&data), 0);
        }
    }
}
