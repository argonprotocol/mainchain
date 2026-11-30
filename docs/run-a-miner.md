# Running a Miner

In this guide, we will walk through the steps to run a miner on the Argon network.

You'll learn how to:

1. Setup a miner machine
2. Acquire Argons and Ownership Tokens
3. Bid for a Mining Slot
4. Start mining and watch for rewards
5. Learn other Mining Rules

## 1. Setup a Miner Machine

### Minimum Server Requirements

Operating System: Ubuntu 22.04

CPU: 4x vCPU Memory: 8 GB Storage: 80 GB with ability to grow if needed. You need 500GB+ if you will
keep a bitcoin full node without pruning, 30GB after you prune down.

### Node Setup

You need the following software installed/accessible. There is an
[Ansible playbook](https://github.com/argonprotocol/argon-ansible) available to help with this
setup. For this guide, we'll show some of the high-level steps.

#### Node Setup 1. Ntp

An NTP client to keep your system clock in sync with the network. You can install NTP with the
following commands:

```bash
sudo apt-get install ntpsec
sudo ufw allow 123/udp
sudo nano /etc/ntp.conf
```

Replace the `server` lines with:

```
 server 0.pool.ntp.org iburst
 server 1.pool.ntp.org iburst
 server 2.pool.ntp.org iburst
 server 3.pool.ntp.org iburst
```

### Node Setup 2. Bitcoin Node

A Bitcoin node that supports Compact Block Filters. You do not need to keep block history - you can
prune up to blocks as of Jan 15, 2025. You can reference the
[Bitcoin Core installation guide](https://bitcoin.org/en/full-node#linux-instructions) for Ubuntu.

> You can install this on the same machine, but do note it will take up a few GB of storage. If you
> install it on another machine, modify your bitcoin.conf as appropriate.

#### Mainnet

Your bitcoin.conf must include the following configs:

```bash
chain=main
blockfilterindex=1
server=1
[main]
rpcauth={{ bitcoin_rpcauth }}
rpcport=8332
rpcbind=127.0.0.1
rpcallowip=127.0.0.1/0
```

---

NOTE: this does not exclude other configs you may need to run your bitcoin node. We are pruning by
default in our own
[setup](https://github.com/argonprotocol/argon-ansible/tree/main/roles/bitcoin/templates/bitcoin.conf.j2).

#### Testnet

If you're connecting to the Argon Testnet, you'll need to connect to the Signet network.

Your bitcoin.conf must include the following configs:

```bash
chain=signet
blockfilterindex=1
server=1
[signet]
rpcauth={{ bitcoin_rpcauth }}
rpcport=18332
rpcbind=127.0.0.1
rpcallowip=127.0.0.1/0
signetchallenge=0014df6edb04cb5d8de5b15a63bdf5883f2eb6678b88
addnode=bitcoin-node0.testnet.argonprotocol.org:38333
```

### Node Setup 3. The Argon software

The Argon software. You can find the latest release on the
[releases page](https://github.com/argonprotocol/mainchain/releases/latest). You're looking for a
file named `argon-node-v<VERSION>-x86_64-unknown-linux-gnu.tar.gz`. Download it to your server. You
probably want to set this up as a systemd service on your own server. The ansible playbook will do
this for you.

You can also use the docker image published on the
[GitHub Container Registry](https://github.com/argonprotocol/mainchain/pkgs/container/argon-miner).

**Network (libp2p) Identity File** You'll need to create an identity file for your node. Internally,
Argon uses [libp2p](https://libp2p.io) to discover and connect to the decentralized network. You can
generate a libp2p identity with the following command:

```bash
 ./argon-node key generate-node-key --file /home/argon/argon-node.key
```

**Notebook Archives** You need to connect to a notebook archive for your environment. This is an s3
compatible host that stores notebooks for all notaries. You can set this with the
`--notebook-archive-hosts` flag. You can create your own host by downloading the existing notebooks
and hosting them on your own s3 compatible host (minIO is an open source option).

Here are some examples:

- Argon Foundation Archive: `https://notebook-archives.argon.network`
- Testnet Archive: `https://testnet-notebook-archive.argonprotocol.org`

**Start Script** You need to launch your node with configurations to connect to the Argon Testnet.

```bash
NOTEBOOK_ARCHIVES="https://notebook-archives.argon.network"
./argon-node --validator \
   --name "Your Node Name" \
   # Control the data location for your node
   # --base-path /path/to/your/node/data \
   # or a path to your testnet chain spec
   --chain testnet \
   # one or more archive host for the notebooks
   --notebook-archive-hosts=$NOTEBOOK_ARCHIVES \
   # the rpc url for your signet bitcoin node with blockfilters enabled
   --bitcoin-rpc-url="http://bitcoin:<ENCODED_PASS>@127.0.0.1:38332" \
   # allow rpc on your local host only by default
   --rpc-port 9944 \
   # don't connect to local peers
   --no-mdns \
   # add detailed logs
   --detailed-log-output \
   # your node identity file for connecting to the network
   --node-key-file /home/argon/argon-node.key
```

**Session Keys:** Once your node is up (the first time ONLY), you need to create session keys for
your node. You can do this with the following command:

```bash
   curl -H "Content-Type: application/json" -d '{"id":1, "jsonrpc":"2.0", "method": "
author_rotateKeys"}' http://localhost:9944/
```

> NOTE: you must keep the output of this command for your mining registration.

## 2. Acquire Argons and Argonots (Ownership Tokens)

Mining requires you to have two tokens: Argons and Argonots (Ownership Tokens). There are initially
100 mining slots available in Argon, each lasting 10 days. So every day, you are bidding for 1 of 10
available slots. This will grow to 1,440 slots as the network grows. Bidding will continue until a
random block less than or equal to 200 ticks before the next slot begins (slots start every 1440
ticks).

At any given time, a mining slot requires you to own and lock 1/100th (or current mining slots) of
the total Ownership Tokens in circulation. And you can (optionally) put yourself ahead of someone
else on the list by bidding more Argons than they have. You will be refunded if you lose out on a
slot.

Mining seats will dynamically adjust for each frame based on the average bid price vs the target.
The number can range from 10-144 seats per frame. You can look up the target price for a frame using
constants `miningSlot.targetPricePerSeat`.

Your bids will go into a bid "pool" for your slot and into the Slot Treasury Pool. This pool helps
grant liquidity to Bitcoin holders when minting is delayed. Vaults are able to crowd-source funds to
this treasury pool and earn profits via its distribution.

You need to set up an account and acquire Argons to bid for a mining slot.

### Mainnet Funds

You can acquire Mainnet argons and argonots by buying them off of decentralized exchanges like
Uniswap, or earning them during the first 10 days of mining (this time before Bidding begins is
referred to as Slot Zero).

### Testnet Funds

In testnet, you can do this by following the steps in the
[Argon Faucet Guide](./account-setup.md#requesting-testnet-funds).

You'll also need to acquire Ownership Tokens. Once Argon is live, you will buy these off of
decentralized like Uniswap, or earn them during the first 10 days of mining (this time before
Bidding begins is referred to as Slot Zero). In the Testnet you can request Argons using a Discord
bot just like the [Argon Faucet](./account-setup.md#requesting-testnet-funds), but you'll use the
slash following command instead:

```bash
/drip - ownership [address]
```

## 3. Bid for a Mining Slot

Now that you have an account with Argons and Argonots (Ownership Tokens), you can bid for a mining
slot. You're bidding for a 10- day period starting at the next block that is divisible by 1440 ticks
(eg, every ticks blocks from the genesis block). Mining bids close in a randomly chosen block within
200 blocks of the next slot. Mining bids begin after a 10-day bootstrap period called "Slot Zero".

> NOTE: in the Testnet, you can start bidding right away.

There are initially 10 mining positions available every "slot", and 100 total miners at genesis.
Each slot will last 10 days, so at any given time, there are 10 overlapping cohorts of miners. Each
day, 1/10th will rotate out and 1/10th will rotate in. Over time, the number of miners will increase
to 1,440.

You are bidding for a slot, and can be outbid at any time by someone who bids more Argons than you.
You can monitor if you currently have a winning slot by looking at the
[Chain State](https://polkadot.js.org/apps/?rpc=wss://rpc.testnet.argonprotocol.org#/chainstate)
under **miningSlot** -> **bidsForNextSlotCohort**. If you are in the `bidsForNextSlotCohort`, you
have a winning bid. You can also monitor for events in each block matching `SlotBidderDropped` to
see if you have been outbid. (Events can be monitored programmatically using the
`@argonprotocol/mainchain` node.js library, or using the `argon-client` rust library, which is a
[`subxt`](https://github.com/paritytech/subxt) based rust library).

To submit your bid, you'll need to submit the signing keys you'll use for the slot. These are the
keys you generated when you created your node [here](#node-setup-3-the-argon-software) -> Session
Keys. You'll submit these as your keys in the mining bid. NOTE: If you want to more carefully create
and backup your keys, you can also generate them individually as shown
[here](https://docs.substrate.io/tutorials/build-a-blockchain/add-trusted-nodes/).

You can bid for a slot by using the Polkadot.js interface
[here](https://polkadot.js.org/apps/?rpc=wss://rpc.testnet.argonprotocol.org#/extrinsics), selecting
`miningSlot` and `bid`.

If you toggle to "Submission", you can submit your bid.
![Polkadot.js - Submit a bid](images/pjs-miningbid.png)

Use `miningSlot.bid(bid, keys, miningAccountId, targetFrameId, maxHash)` to submit a public opening
bid. Read `miningSlot.nextFrameId` for the target frame. A `null` target frame selects the current
auction when the transaction executes; an explicit frame rejects the bid if the auction has changed.
Pass `null` for `maxHash` for a new fixed-price bid. A hashless replacement of an automatic winner
retains automatic bidding and sets its maximum to `max(existingMax, newBid)`. Clients returned by
the Node.js SDK's `getClient()` also support `miningSlot.bid(bid, keys, miningAccountId)`,
defaulting both trailing arguments to `null`. Plain Polkadot.js clients must supply all five
arguments.

For automatic bidding, the Node.js client's `createMiningBidCommitment` helper accepts `bid`, `max`,
the target frame, accounts and keys, and returns `maxHash` and a random salt. Keep the maximum and
salt private until the initial bid is included. Pass that explicit frame with the commitment, so an
auction change rejects the transaction instead of submitting a commitment for a different frame. The
public `bid` is visible immediately.

If the initial bid is included in block B, disclose its maximum with
`miningSlot.bidMax(max, salt, miningAccountId, targetFrameId)` in any block from **B+1 through
B+5**, inclusive. Pass the same explicit frame used to create the original bid's hash; a different
frame rejects the reveal with `WrongBidFrame`. The hash must match the original submission. With
live clearing, public openings compete together at the end of their inclusion block B. A valid
maximum disclosed in B+2 competes at the end of B+2. The disclosure deadline is B+5. Fixed-price
bids require no disclosure. A missing, invalid, or unfunded maximum leaves an accepted opening
valid. Transaction success means the bid or disclosure was queued. Canonical winners and paid prices
are published in `bidsForNextSlotCohort` after that block; bidder and price-change events describe
the result.

Amounts are in microgons and must be multiples of 10,000 (0.01 ARGON). Each block clears its maximum
disclosures before its new public openings. All openings in that block share one entry cutoff after
those maximum changes: when seats are full, the public `bid` must exceed the lowest funded maximum
among the winners. A queued opening can therefore be rejected even if it preceded the disclosures in
extrinsic order. Matching the lowest paid price is insufficient.

Opening eligibility is retained through the disclosure deadline even if the opening loses its seat.
An eligible losing bidder can still disclose a maximum that wins or raises winning prices. Original
submission block and batch position determine tie priority; disclosure order within a block does
not. Disclosures in different blocks can affect intervening prices and admission.

To adjust a settled winner's maximum up or down, submit a single
`miningSlot.bidMax(newMax, null, miningAccountId, targetFrameId)` transaction from its existing
funding account. The `null` salt explicitly selects an immediate update; it does not require a new
`bid` commitment. The new maximum must be at least the actual paid bid when the transaction
executes, including any earlier automatic price increases, and use the same 10,000-microgon
increments. Setting the maximum equal to the paid bid stops further automatic increases immediately.

Updates preserve the paid bid, keys, collateral, and original commitment priority. The ceiling can
exceed the wallet's available balance. At clearing, all miners funded by that wallet share its
available budget. No funds move during a maximum update. The new ceiling is used by subsequent
auction admission and settlement, including batches already pending for other miners. Immediate
increases can therefore respond to disclosed competing maxima. Updating a fixed-price winner enables
automatic bidding at the new ceiling.

Immediate updates are rejected while that miner has any pending bid or after auction admission
closes. A supplied salt always selects the original commit/reveal behavior and must match a pending
commitment; an old reveal cannot update a settled maximum. Initial automatic bids still require
`bid` followed by `bidMax` with the salt.

To replace an automatic winner's public minimum or keys without a new commitment, submit
`miningSlot.bid(newMin, keys, miningAccountId, targetFrameId, null)` from the same funding account.
The new minimum must be at least the current paid price. Its maximum becomes
`max(existingMax, newMin)`. For a 100-to-200 bid, a new minimum of 150 keeps the maximum at 200. A
new minimum of 250 raises both values to 250. The bid keeps its automatic status and original tie
priority in both cases. The replacement requires no maximum disclosure. With live clearing, it
clears at the end of its inclusion block. Existing fixed-price winners still use fixed-price
replacements that must exceed their previous maximum. New hashless bids are fixed-price.

Earlier disclosures in the replacement's clearing block may raise the paid price or evict the miner.
A hashless automatic replacement is rejected if its minimum has fallen below that paid price or the
miner is no longer seated. An unfunded replacement preserves a still-winning offer. The existing
ceiling remains active while the replacement is queued; only the winning price is collected, using
the funding wallet's shared budget.

A fresh committed `bid` remains available to replace the public amount or keys with a newly
committed maximum. An accepted committed opening replaces the previous ceiling with its public
amount until the new maximum is disclosed. An opening below the incumbent's paid price cannot reduce
that price or replace its current offer; a valid maximum adjustment can still apply when disclosed.
An incumbent-only adjustment admitted below the entry cutoff cannot reenter after eviction.

Successful immediate changes emit `BidMaxUpdated` without incrementing bid-activity or
accepted-price statistics. Later automatic price increases are counted normally. Lowering a maximum
does not refund paid funds; it frees unused headroom for other bids from the same funding account.

Disclosing a maximum sets a price ceiling. At clearing, the wallet can use its spendable balance and
the bids it has already paid for seats in that auction. Only the winning price is collected.
Automatic bids pay the smallest winning price allowed by their public bid and maximum. Accepted
prices cannot decrease. Fixed-price bids win maximum ties, followed by original submission order.
Losing commitments retain collateral while a maximum can still be disclosed. Once a disclosure is
processed or the deadline expires, unused collateral is released. Fixed-price submissions resolve in
their inclusion block. Resolved commitments allow subsequent submissions and saltless maximum
updates without waiting for the original deadline. Expiry never replays an applied maximum or
removes a winning opening. New submissions close before activation, but already queued bids retain
their full five-block disclosure window, including when random bidding closure occurs.

When upgrading from mining-slot storage version 12, the new replacement rule takes effect
immediately. If you already hold a winning automatic bid in the current auction, you can replace its
minimum without a new hash as soon as the upgrade lands. That auction keeps its five-block
settlement delay. A replacement included in block B settles at the end of B+5, and bids already
pending at the upgrade settle on their original schedule. If the chain is upgrading from an earlier
version that only supported fixed-price bids, the current auction finishes with fixed-price bidding.
Live clearing for openings and disclosures starts with the next auction. Fresh chains use live
clearing from genesis.

Immediate clearing preserves the existing call encoding and pending-bid storage encoding. Use
refreshed runtime metadata/bindings for the added storage queries. Clients predating the unified
`bid` arguments and optional `bidMax` salt must update their calls and rebuild transactions encoded
with those earlier interfaces.

`historicalBidsPerSlot.bidsCount` counts each committed bid submission, including replacements and
submissions that later lose or become unfunded during clearing. Each automatic increase of an
existing standing winner's paid price adds one count. Reveals, unchanged prices, immediate failures,
and bids rolled back by an enclosing batch add no count. A submission's initial opening price is
part of that submission and is not counted twice. A disclosure that raises a standing winner's paid
price counts that actual automatic increase once. Deadline cleanup adds no price observations. The
minimum, maximum, and sum describe accepted bid prices, including automatic increases; losing
submissions do not contribute a price.

### 4. Start Mining and Watch for Rewards

Once you have successfully bid for a mining slot, you can start mining. You will win blocks with an
average equal split with however many other active miners there are. A miner wins blocks in two
ways:

1. Your node is selected as the XOR closest node to a block vote submitted in a notebook for the
   current tick. The miner with the closest XOR distance of their Authority ID (the key you
   registered as a _BlockSealAuthority Key_) to the block vote key will win the block. This block
   will always take priority over the second method.
2. Your node solves a Proof of Compute (RandomX) hash that is less than the current difficulty
   target. These blocks are considered "secondary" and will only be included if no primary block is
   available. You can fill in as many "compute" blocks as you want, but you will only get rewards if
   you are able to include new Notebooks in the block.

You can monitor your mining rewards by checking the
[Block Explorer](https://polkadot.js.org/apps/?rpc=wss://rpc.testnet.argonprotocol.org#/explorer)
and watching for blocks created by your account.
![Polkadot.js - Block Explorer](images/pjs-blockexplorer.png)

Your rewards will consist of Argons and Ownership Tokens (Argonots). _Argons_ - Argons rewarded per
block follow a growth curve like the system mint (which is based on the price difference from the
target price on Uniswap). In any given block, the Argon rewards will fluctuate by dividing the mint
amount by 10 days worth of blocks. Every cohort has an assigned block reward, which can be found in
Polkadot.js looking up `BlockRewards -> BlockRewardsByCohort (your cohort)`. These rewards have a
floor that started at 0.5 Argons per block and will grow to 5 argons per block over the course of a
year. _Argonots_ - Argonots per block have been set to low amounts to start and will grow over the
course of a year to 5 Ownership Tokens per block, then they will decrease by half every 2.1 million
blocks (blocks are on average every minute). From runtime 162, mining rewards accrue in Treasury
Positions. Call `treasuryPositions.collect()` from the earning account to transfer the available
ARGON and Argonots to your wallet. You can view your collected Ownership tokens using the
[Chainstate](https://polkadot.js.org/apps/?rpc=wss://rpc.testnet.argonprotocol.org#/chainstate) tab
in Polkadot.js and looking up `Ownership -> Accounts (your account)`.
![Polkadot.js - Ownership](images/pjs-ownership.png)

### 5. Learn other Mining Rules

## Phases

### Slot Zero

The first phase of mining was a compute phase. Argon compute mining uses `Randomx` to solve a hash
that is less than the current difficulty target. This phase lasted from January 15th until February
24th, 2025.

### Slot Bidding

After this point, there are 10 mining slots per day (each lasting 10 days). To bid for a mining
slot, your registering account must possess at least the current `ArgonotsPerMiningSeat` amount of
Ownership Tokens (argonots). The number of tokens is updated at the end of each frame based on the
previous frame's winning bids. The new value is calculated by:

- taking the median bid from the winning bids in `BidsForNextSlotCohort`
- doubling that bid's Argon value and converting into argonots using the previous frame's average
  Argonot price

These values can be found in the mining and price pallets:

- `ArgonotsPerMiningSeat`: the current number of Ownership Tokens needed to bid for a slot
- `BidsForNextSlotCohort`: the current winning bids for miners for the slot starting in the next
  frame
- `HistoricArgonotAverageByFrame`: the recorded average Argonot price for completed frames

#### Frame

A frame in argon is the 24 hours between the start of two different mining cohorts. Each miner
operates for 10 frames. A frame starts with the bidding start time (noon EDT), and ends the next day
at noon EDT. Frame 0 was the first day of bidding, and frame 1 began once the first miners were
selected. This occurred on February 24th, 2025 at 12pm EDT.

#### Slot Bid End-time

Slot bidding is for the next slot, and the end time is a random block within 200 blocks of the next
slot. Randomization is determined from the block "seal" used to close a block. You can see if
bidding has closed by looking at the `IsNextSlotBiddingOpen` variable in the mining_slot pallet.

## Block Rewards

Block rewards are given for each closed block as both Argons and Ownership Tokens (Argonots).

Block rewards have a baseline of 0.5 Argons and 0.5 Argonots per block, and increase by 1 milligon
(1/10th of an Argon) every 118 ticks until they reach 5 Argon(ot)s. NOTE: for Argons, this is the
minimum baseline. See more below. Ownership Tokens will become deflationary after the 5 argonot
peek, with the block reward halving every 2.1 million blocks.

The baseline amount of Argons per block are scaled based on the price of Argons on Uniswap.
Increases will cause the reward to increase by the amount / 14,400 and likewise for decreases. This
amount cannot go below the baseline block rewards described above (0.5 argons increasing 1 milligon
every 118 blocks).

The amount of eligible block rewards are also scaled by the number of notebooks included in a block
vs the active notaries. If no "current" notebooks are included, the block reward is only 1 microgon
(eg, you are mostly just earning fees). Current means the notebook tick is one prior to the block
tick.

NOTE: a miner earns 75% of the block rewards, and the vote creator earns 25% of the block rewards.
If no vote creator is involved, the 25% are not issued.

### Vote Creator

When you are a bid-winning miner, you are processing "votes" for which block to follow that are
produced by any Argon holder who has accumulated "tax" on their Argons. Tax is created when you send
Argons via a Localchain or when you settle a payment channel via a Localchain. The miner with the
mining account id + slot block hash closest in XOR distance to the vote will be selected to create
the block. This vote creator will be rewarded with 25% of the block rewards.

## Max Blocks Per Tick

Up to 60 blocks can be created per tick (this is only relevant to the compute phase). Only a single
block can be created per tick with vote blocks. The 60th block per tick must have notebooks included
to be accepted.

## Block Priority

During compute mining, the best block will be the block with the highest aggregate difficulty.
During the vote creator phase, the block sorting is as follows:

1. If a vote block, the block with the most notebooks
2. The most voting power (aka, the most notebooks included with votes. The power is the aggregate
   argons spent on the votes)
3. Vote blocks are preferred over compute blocks
4. The strongest seal strength (aka, the smallest vote proof hash, whose calculation can be found in
   the `block_seal::find_vote_block_seals`)
5. Finally, the block with the most aggregate compute difficulty
