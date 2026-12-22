# Frames of a real iPhone

`iphone-ios26-ch44.pcap` is cut from `tests/captures/receive-ios26.x-mt7925e-ch44-1.pcap` of
[owly](https://github.com/t4t5/owly), commit b611c30, MIT (`LICENSE-owly`). compote made no
capture. What was kept, unchanged: the iPhone's periodic beacons, its first 12 master beacons,
its first 40 data frames and its requests for block acknowledgement.

owly had already made it anonymous: every MAC address is a stand-in, names, mDNS records and
packet contents are blank, and the time counts from the first frame.
