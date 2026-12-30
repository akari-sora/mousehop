# webrtc-util 0.11.0 with one change

Source: https://static.crates.io/crates/webrtc-util/webrtc-util-0.11.0.crate

`src/conn/conn_udp_listener.rs`: the receive loop left on any error of `recv_from`. On
Windows a UDP socket reports WSAECONNRESET after a datagram met a closed port. So once a
connected peer restarted, the listener was dead while the process looked healthy, and no
peer could connect until Mousehop itself was restarted. The loop now goes on after errors
that concern a single datagram (`is_about_one_datagram`).
