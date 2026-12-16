import { useState } from "react";
import {
  FlatList,
  Modal,
  Pressable,
  ScrollView,
  StyleSheet,
  Switch,
  Text,
  TextInput,
  View,
} from "react-native";
import {
  ActionButton,
  Card,
  commonStyles,
  Muted,
  PageHeader,
  Row,
  Screen,
  SectionTitle,
  chipStyle,
} from "./components";
import { useTheme } from "./theme";
import { checklistItems, useCrewStore } from "./state/crewStore";

export function ConnectScreen({ onDemo }: { onDemo: () => void | Promise<void> }) {
  const t = useTheme();
  const openingSample = useCrewStore((s) => s.openingSample);
  const storageError = useCrewStore((s) => s.storageError);
  return (
    <Screen>
      <ScrollView
        contentContainerStyle={[commonStyles.scroll, styles.connect]}
        keyboardShouldPersistTaps="handled"
      >
        <View style={styles.connectBrand}>
          <View style={[styles.brandMark, { backgroundColor: t.accent }]} />
          <Text style={[styles.brandText, { color: t.text }]}>RELAY</Text>
        </View>
        <Text style={[styles.connectTitle, { color: t.text }]}>
          Your crew, in sync.
        </Text>
        <Muted>
          Connect to your church&apos;s Relay server to see your call time, team
          chat, checklist, files, and intercom.
        </Muted>
        <Card>
          <SectionTitle title="Join your church" detail="Pairing foundation" />
          <Muted>
            QR invitations, server discovery, and Relay account sign-in will be
            connected in the onboarding milestone.
          </Muted>
          <ActionButton
            title="Church pairing is not connected yet"
            onPress={() => {}}
            secondary
            disabled
          />
        </Card>
        <View style={styles.demoBlock}>
          <Muted>Explore the shared app foundation</Muted>
          <ActionButton title={openingSample ? "Opening local sample…" : "Open sample church"} onPress={() => void onDemo()} secondary disabled={openingSample} />
          {storageError ? <Muted>{storageError}</Muted> : null}
          <Muted>The sample is local only. It does not connect to Relay.</Muted>
        </View>
      </ScrollView>
    </Screen>
  );
}

export function HomeScreen({ onProfile }: { onProfile: () => void }) {
  const t = useTheme();
  const name = useCrewStore((s) => s.displayName);
  const connection = useCrewStore((s) => s.connection);
  const completed = useCrewStore(
    (s) => Object.values(s.checklist).filter(Boolean).length,
  );
  const unread = useCrewStore((s) => s.messages.filter((m) => !m.mine).length);
  const pageAcknowledged = useCrewStore((s) => s.pageAcknowledged);
  const acknowledgePage = useCrewStore((s) => s.acknowledgePage);
  return (
    <Screen>
      <PageHeader
        title={`Hi, ${name.split(" ")[0]}`}
        trailing={
          <Pressable onPress={onProfile} accessibilityLabel="Open profile">
            <Text
              style={[
                styles.avatar,
                { color: t.text, backgroundColor: t.surfaceRaised },
              ]}
            >
              {name
                .split(" ")
                .map((part) => part[0])
                .join("")}
            </Text>
          </Pressable>
        }
      />
      <ScrollView
        showsVerticalScrollIndicator={false}
        contentContainerStyle={styles.homeScroll}
      >
        <View style={[styles.serviceHero, { backgroundColor: t.hero }]}>
          <View style={styles.heroTop}>
            <View style={styles.heroChurch}>
              <View style={[styles.heroStatusDot, { backgroundColor: t.heroAccent }]} />
              <Text style={[styles.heroStatus, { color: t.heroText }]}>{connection} · Grace Church</Text>
            </View>
            <Text style={[styles.heroService, { color: t.heroMuted }]}>SUNDAY WORSHIP  ·  9:00 AM</Text>
          </View>
          <Text style={[styles.heroEyebrow, { color: t.heroAccent }]}>ON STAGE NOW</Text>
          <Text style={[styles.heroTitle, { color: t.heroText }]}>Mercy at{`\n`}the Table</Text>
          <View style={[styles.heroDivider, { backgroundColor: t.heroRaised }]} />
          <View style={styles.heroBottom}>
            <View style={styles.heroNextMark} />
            <Text style={[styles.heroNext, { color: t.heroMuted }]}>UP NEXT</Text>
            <Text style={[styles.heroNextItem, { color: t.heroText }]}>Offering</Text>
          </View>
          <View style={[styles.heroOrb, { borderColor: t.heroRaised }]} />
        </View>

        <View style={[styles.dayCard, { backgroundColor: t.surface, borderColor: t.border }]}>
          <View style={styles.dayHeading}>
            <View>
              <Text style={[styles.homeSectionTitle, { color: t.text }]}>Your day</Text>
              <Text style={[styles.daySubhead, { color: t.muted }]}>You&apos;re on camera 2</Text>
            </View>
            <View style={[styles.checkInPill, { backgroundColor: t.surfaceRaised }]}>
              <Text style={[styles.checkInText, { color: t.success }]}>CHECKED IN</Text>
            </View>
          </View>
          <View style={[styles.dayDivider, { backgroundColor: t.border }]} />
          <View style={styles.statRow}>
            <Stat t={t} label="Call time" value="8:30 AM" />
            <Stat t={t} label="Checklist" value={`${completed}/${checklistItems.length}`} />
            <Stat t={t} label="Messages" value={`${unread} new`} />
          </View>
        </View>

        {!pageAcknowledged ? (
          <View style={[styles.pageAlert, { backgroundColor: t.surfaceRaised }]}>
            <View style={styles.pageAlertTop}>
              <View style={[styles.pageAlertIcon, { backgroundColor: t.accent }]}>
                <Text style={[styles.pageAlertIconText, { color: t.accentText }]}>!</Text>
              </View>
              <View style={styles.pageAlertCopy}>
                <Text style={[styles.pageAlertEyebrow, { color: t.success }]}>A NOTE FOR YOU  ·  7:52 AM</Text>
                <Text style={[styles.pageAlertText, { color: t.text }]}>Check in with the stage manager before rehearsal.</Text>
              </View>
            </View>
            <Pressable
              accessibilityRole="button"
              onPress={acknowledgePage}
              style={({ pressed }) => [styles.acknowledge, { backgroundColor: t.surface, opacity: pressed ? 0.72 : 1 }]}
            >
              <Text style={[styles.acknowledgeText, { color: t.text }]}>Got it</Text>
              <Text style={[styles.acknowledgeArrow, { color: t.muted }]}>›</Text>
            </Pressable>
          </View>
        ) : null}

        <View style={styles.sectionHeadingRow}>
          <Text style={[styles.homeSectionTitle, { color: t.text }]}>Today&apos;s plan</Text>
          <Text style={[styles.planCount, { color: t.muted }]}>4 moments</Text>
        </View>
        <View style={[styles.scheduleCard, { backgroundColor: t.surface, borderColor: t.border }]}>
          {[
            "Welcome and countdown",
            "Goodness of God",
            "Announcements",
            "Mercy at the Table",
          ].map((item, i) => (
            <PlanRow key={item} item={item} active={i === 3} last={i === 3} />
          ))}
        </View>

        <View style={styles.sectionHeadingRow}>
          <Text style={[styles.homeSectionTitle, { color: t.text }]}>From your team</Text>
          <Text style={[styles.planCount, { color: t.success }]}>{unread} unread</Text>
        </View>
        <View style={[styles.messageCard, { backgroundColor: t.surface, borderColor: t.border }]}>
          <View style={[styles.messageAvatar, { backgroundColor: t.hero }]}>
            <Text style={[styles.messageAvatarText, { color: t.heroText }]}>DS</Text>
          </View>
          <View style={styles.messageCopy}>
            <View style={styles.messageHeading}>
              <Text style={[styles.messageName, { color: t.text }]}>Dev Shah</Text>
              <Text style={[styles.messageTime, { color: t.muted }]}>8:18 AM</Text>
            </View>
            <Text style={[styles.messageBody, { color: t.muted }]}>Camera 3 is ready on the center aisle.</Text>
          </View>
        </View>
      </ScrollView>
    </Screen>
  );
}

export function ChatScreen() {
  const t = useTheme();
  const [draft, setDraft] = useState("");
  const channel = useCrewStore((s) => s.channel);
  const setChannel = useCrewStore((s) => s.setChannel);
  const allMessages = useCrewStore((s) => s.messages);
  const messages = allMessages.filter((m) => m.channel === channel);
  const send = useCrewStore((s) => s.sendMessage);
  const storageError = useCrewStore((s) => s.storageError);
  return (
    <Screen>
      <PageHeader title="Chat" />
      <View style={styles.channelRow}>
        {["Everyone", "Production", "Camera ops"].map((item) => (
          <Pressable
            key={item}
            onPress={() => setChannel(item)}
            style={[styles.chip, chipStyle(t, item === channel)]}
          >
            <Text
              style={[
                styles.chipText,
                { color: item === channel ? t.accentText : t.text },
              ]}
            >
              {item}
            </Text>
          </Pressable>
        ))}
      </View>
      <FlatList
        data={messages}
        keyExtractor={(m) => m.id}
        contentContainerStyle={styles.messages}
        renderItem={({ item }) => (
          <View
            style={[
              styles.message,
              {
                alignSelf: item.mine ? "flex-end" : "flex-start",
                backgroundColor: item.mine ? t.bubbleMine : t.surface,
                borderColor: t.border,
              },
            ]}
          >
            <Text style={[styles.body, { color: t.text }]}>{item.text}</Text>
            <Text style={[styles.meta, { color: t.muted }]}>
              {item.author} · {item.time}{item.deliveryState === "pending" ? " · Waiting for connection" : ""}
            </Text>
          </View>
        )}
        ListEmptyComponent={<Muted>No messages in this channel yet.</Muted>}
      />
      <View
        style={[
          styles.composer,
          { borderTopColor: t.border, backgroundColor: t.background },
        ]}
      >
        {storageError ? <Muted>{storageError}</Muted> : null}
        <TextInput
          value={draft}
          onChangeText={setDraft}
          placeholder={`Message ${channel}`}
          placeholderTextColor={t.muted}
          style={[
            styles.messageInput,
            {
              color: t.text,
              borderColor: t.border,
              backgroundColor: t.surface,
            },
          ]}
          returnKeyType="send"
          onSubmitEditing={() => {
            void send(draft);
            setDraft("");
          }}
        />
        <Pressable
          accessibilityRole="button"
          onPress={() => {
            void send(draft);
            setDraft("");
          }}
          style={[styles.send, { backgroundColor: t.accent }]}
        >
          <Text style={[styles.sendText, { color: t.accentText }]}>Send</Text>
        </Pressable>
      </View>
    </Screen>
  );
}

export function ChecklistScreen() {
  const t = useTheme();
  const checklist = useCrewStore((s) => s.checklist);
  const toggle = useCrewStore((s) => s.toggleChecklist);
  const storageError = useCrewStore((s) => s.storageError);
  const count = Object.values(checklist).filter(Boolean).length;
  return (
    <Screen>
      <PageHeader title="Checklist" />
      <ScrollView contentContainerStyle={commonStyles.scroll}>
        <Card>
          <SectionTitle
            title="Camera 2"
            detail={`${count} of ${checklistItems.length} complete`}
          />
          {storageError ? <Muted>{storageError}</Muted> : null}
          <View style={[styles.progress, { backgroundColor: t.surfaceRaised }]}>
            <View
              style={[
                styles.progressFill,
                {
                  backgroundColor: t.accent,
                  width: `${(count / checklistItems.length) * 100}%`,
                },
              ]}
            />
          </View>
          {checklistItems.map((item) => (
            <Pressable
              key={item}
              onPress={() => void toggle(item)}
              style={[styles.checkItem, { borderBottomColor: t.border }]}
            >
              <Text
                style={[
                  styles.checkMark,
                  { color: checklist[item] ? t.success : t.muted },
                ]}
              >
                {checklist[item] ? "✓" : "○"}
              </Text>
              <Text
                style={[
                  styles.body,
                  {
                    color: checklist[item] ? t.muted : t.text,
                    textDecorationLine: checklist[item]
                      ? "line-through"
                      : "none",
                    flex: 1,
                  },
                ]}
              >
                {item}
              </Text>
            </Pressable>
          ))}
        </Card>
        <Card>
          <SectionTitle title="Everyone" detail="1 of 2" />
          <PlanRow item="Pray with the team at 8:45" active={false} />
          <PlanRow item="Check in with your team lead" active />
        </Card>
      </ScrollView>
    </Screen>
  );
}

export function FilesScreen() {
  const t = useTheme();
  const [query, setQuery] = useState("");
  const [selectedFile, setSelectedFile] = useState<{
    title: string;
    detail: string;
  } | null>(null);
  const files = [
    { icon: "PDF", title: "Shot list, Sunday", detail: "PDF · 2 pages" },
    { icon: "▶", title: "Framing the pulpit", detail: "Video · YouTube" },
    { icon: "DOC", title: "Volunteer handbook", detail: "Link · Google Docs" },
  ].filter((file) =>
    file.title.toLowerCase().includes(query.trim().toLowerCase()),
  );
  return (
    <Screen>
      <PageHeader title="Files" />
      <ScrollView contentContainerStyle={commonStyles.scroll}>
        <TextInput
          value={query}
          onChangeText={setQuery}
          placeholder="Search files and links"
          placeholderTextColor={t.muted}
          style={[
            styles.input,
            {
              color: t.text,
              borderColor: t.border,
              backgroundColor: t.surface,
            },
          ]}
        />
        <Card>
          <SectionTitle
            title="Service resources"
            detail={`${files.length} items`}
          />
          {files.map((file) => (
            <Pressable
              key={file.title}
              onPress={() => setSelectedFile(file)}
              style={[styles.fileRow, { borderBottomColor: t.border }]}
            >
              <View
                style={[styles.fileIcon, { backgroundColor: t.surfaceRaised }]}
              >
                <Text style={[styles.fileIconText, { color: t.text }]}>
                  {file.icon}
                </Text>
              </View>
              <View style={{ flex: 1 }}>
                <Text style={[styles.label, { color: t.text }]}>
                  {file.title}
                </Text>
                <Muted>{file.detail}</Muted>
              </View>
              <Text style={[styles.arrow, { color: t.muted }]}>›</Text>
            </Pressable>
          ))}
          {files.length === 0 ? (
            <Muted>No matching files or links.</Muted>
          ) : null}
        </Card>
      </ScrollView>
      <Modal
        visible={selectedFile !== null}
        transparent
        animationType="slide"
        onRequestClose={() => setSelectedFile(null)}
      >
        <Pressable style={styles.scrim} onPress={() => setSelectedFile(null)} />
        <View style={[styles.sheet, { backgroundColor: t.background }]}>
          <View style={[styles.grabber, { backgroundColor: t.border }]} />
          <SectionTitle
            title={selectedFile?.title ?? "Resource"}
            detail={selectedFile?.detail}
          />
          <Muted>
            Resource previews will open here when the Relay files API is
            connected.
          </Muted>
          <ActionButton
            title="Done"
            onPress={() => setSelectedFile(null)}
            secondary
          />
        </View>
      </Modal>
    </Screen>
  );
}

export function TalkScreen() {
  const selected = useCrewStore((s) => s.talkChannel);
  const setSelected = useCrewStore((s) => s.setTalkChannel);
  const talking = useCrewStore((s) => s.talking);
  const setTalking = useCrewStore((s) => s.setTalking);
  const palette = talkPalette;
  const channels = [
    { name: "Production", detail: "4 online", state: "TEAM CHANNEL" },
    { name: "Stage", detail: "Listen only", state: "MONITOR" },
    { name: "Worship", detail: "Not joined", state: "AVAILABLE" },
    { name: "Hosts", detail: "Not joined", state: "AVAILABLE" },
  ];
  const people = [
    { initials: "MO", name: "Morgan", color: "#5D9CEC" },
    { initials: "DS", name: "Dev", color: "#BD7BF2" },
    { initials: "PN", name: "Priya", color: "#ED9A61" },
    { initials: "YO", name: "You", color: palette.green },
  ];
  return (
    <Screen backgroundColor={palette.background}>
      <View style={talkStyles.page}>
        <View style={talkStyles.header}>
          <View>
            <Text style={talkStyles.eyebrow}>RELAY INTERCOM</Text>
            <Text style={talkStyles.title}>Talk</Text>
          </View>
          <View style={talkStyles.offlineBadge}>
            <View style={[talkStyles.dot, { backgroundColor: palette.amber }]} />
            <Text style={talkStyles.badgeText}>AUDIO OFFLINE</Text>
          </View>
        </View>

        <ScrollView
          style={talkStyles.list}
          contentContainerStyle={talkStyles.scrollContent}
          showsVerticalScrollIndicator={false}
        >
          <View style={talkStyles.sectionHeading}>
            <Text style={talkStyles.sectionTitle}>TALKGROUPS</Text>
            <Text style={talkStyles.sectionDetail}>Choose where to talk</Text>
          </View>
          <View style={talkStyles.channelList}>
            {channels.map((channel) => {
              const active = channel.name === selected;
              return (
                <Pressable
                  key={channel.name}
                  accessibilityRole="button"
                  accessibilityState={{ selected: active }}
                  onPress={() => setSelected(channel.name)}
                  style={({ pressed }) => [
                    talkStyles.channel,
                    active && talkStyles.channelActive,
                    pressed && talkStyles.channelPressed,
                  ]}
                >
                  <View style={[talkStyles.channelMark, active && talkStyles.channelMarkActive]}>
                    <Text style={[talkStyles.channelSymbol, active && talkStyles.channelSymbolActive]}>
                      {active ? "◉" : "◌"}
                    </Text>
                  </View>
                  <View style={talkStyles.channelCopy}>
                    <Text style={talkStyles.channelName}>{channel.name}</Text>
                    <Text style={talkStyles.channelDetail}>{channel.detail}</Text>
                  </View>
                  <View style={talkStyles.channelRight}>
                    <Text style={[talkStyles.channelState, active && talkStyles.channelStateActive]}>
                      {channel.state}
                    </Text>
                    <Text style={talkStyles.chevron}>›</Text>
                  </View>
                </Pressable>
              );
            })}
          </View>

          <View style={talkStyles.activeCard}>
            <View style={talkStyles.activeHead}>
              <Text style={talkStyles.activeTitle}>{selected.toUpperCase()} · 4 HERE</Text>
              <View style={talkStyles.livePill}><View style={[talkStyles.dot, { backgroundColor: palette.green }]} /><Text style={talkStyles.liveText}>READY</Text></View>
            </View>
            <View style={talkStyles.people}>
              {people.map((person) => (
                <View key={person.name} style={talkStyles.person}>
                  <View style={[talkStyles.avatar, { backgroundColor: person.color }]}>
                    <Text style={talkStyles.avatarText}>{person.initials}</Text>
                  </View>
                  <Text style={talkStyles.personName}>{person.name}</Text>
                </View>
              ))}
            </View>
          </View>
          <Text style={talkStyles.demoNote}>Sample interface · Voice is not connected</Text>
        </ScrollView>

        <View style={talkStyles.pttDock}>
          <View style={talkStyles.pttCopy}>
            <Text style={talkStyles.pttLabel}>{talking ? "DEMO TRANSMIT" : "PUSH TO TALK"}</Text>
            <Text style={talkStyles.pttHint}>{talking ? "No audio is being sent" : `Holding for ${selected}`}</Text>
          </View>
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={talking ? "Demo transmitting. Release to stop." : "Hold to talk. Demo only, no audio connected."}
            onPressIn={() => setTalking(true)}
            onPressOut={() => setTalking(false)}
            onBlur={() => setTalking(false)}
            style={({ pressed }) => [talkStyles.pttButton, (pressed || talking) && talkStyles.pttButtonActive]}
          >
            <View style={talkStyles.mic}>
              <View style={[talkStyles.micCapsule, talking && talkStyles.micActive]} />
              <View style={[talkStyles.micArc, talking && talkStyles.micActive]} />
              <View style={[talkStyles.micStem, talking && talkStyles.micActive]} />
              <View style={[talkStyles.micBase, talking && talkStyles.micActive]} />
            </View>
            <Text style={[talkStyles.pttButtonText, talking && talkStyles.pttButtonTextActive]}>{talking ? "ON" : "HOLD"}</Text>
          </Pressable>
        </View>
      </View>
    </Screen>
  );
}

const talkPalette = {
  background: "#F5F7F3",
  panel: "#FFFFFF",
  panelActive: "#EAF2E9",
  border: "#D9E3DA",
  text: "#17231D",
  muted: "#65756D",
  green: "#00834F",
  amber: "#A66C18",
};

const talkStyles = StyleSheet.create({
  page: { flex: 1, paddingHorizontal: 20, paddingTop: 10 },
  header: { minHeight: 68, flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  eyebrow: { color: "#00834F", fontSize: 10, fontWeight: "800", letterSpacing: 2 },
  title: { color: "#17231D", fontSize: 28, fontWeight: "800", marginTop: 3 },
  offlineBadge: { flexDirection: "row", alignItems: "center", gap: 7, paddingHorizontal: 11, paddingVertical: 8, borderRadius: 16, borderWidth: 1, borderColor: "#E8D3A9", backgroundColor: "#FFF6E5" },
  badgeText: { color: "#875A16", fontSize: 9, fontWeight: "800", letterSpacing: 0.7 },
  dot: { width: 7, height: 7, borderRadius: 4 },
  list: { flex: 1 },
  scrollContent: { paddingTop: 14, paddingBottom: 14 },
  sectionHeading: { marginBottom: 10 },
  sectionTitle: { color: "#17231D", fontSize: 13, fontWeight: "800", letterSpacing: 1.1 },
  sectionDetail: { color: "#65756D", fontSize: 12, marginTop: 4 },
  channelList: { gap: 7 },
  channel: { minHeight: 64, flexDirection: "row", alignItems: "center", paddingHorizontal: 12, borderRadius: 16, borderWidth: 1, borderColor: "#D9E3DA", backgroundColor: "#FFFFFF" },
  channelActive: { borderColor: "#00834F", backgroundColor: "#EAF2E9" },
  channelPressed: { opacity: 0.75 },
  channelMark: { width: 38, height: 38, borderRadius: 12, alignItems: "center", justifyContent: "center", backgroundColor: "#F0F3EF" },
  channelMarkActive: { backgroundColor: "#D8EBDD" },
  channelSymbol: { color: "#65756D", fontSize: 21 },
  channelSymbolActive: { color: "#00834F" },
  channelCopy: { flex: 1, marginLeft: 11 },
  channelName: { color: "#17231D", fontSize: 15, fontWeight: "700" },
  channelDetail: { color: "#65756D", fontSize: 11, marginTop: 3 },
  channelRight: { alignItems: "flex-end", gap: 3 },
  channelState: { color: "#87968E", fontSize: 8, fontWeight: "700", letterSpacing: 0.55 },
  channelStateActive: { color: "#00834F" },
  chevron: { color: "#87968E", fontSize: 19, lineHeight: 20 },
  activeCard: { marginTop: 13, padding: 13, borderRadius: 17, borderWidth: 1, borderColor: "#D9E3DA", backgroundColor: "#FFFFFF" },
  activeHead: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  activeTitle: { color: "#43534A", fontSize: 10, fontWeight: "800", letterSpacing: 0.8 },
  livePill: { flexDirection: "row", alignItems: "center", gap: 5, borderRadius: 10, paddingHorizontal: 8, paddingVertical: 5, backgroundColor: "#E5F3E9" },
  liveText: { color: "#00834F", fontSize: 8, fontWeight: "800", letterSpacing: 0.7 },
  people: { flexDirection: "row", justifyContent: "space-between", marginTop: 12 },
  person: { alignItems: "center", minWidth: 48 },
  avatar: { width: 37, height: 37, borderRadius: 19, alignItems: "center", justifyContent: "center", borderWidth: 2, borderColor: "#FFFFFF" },
  avatarText: { color: "white", fontSize: 10, fontWeight: "800" },
  personName: { color: "#65756D", fontSize: 10, marginTop: 5 },
  demoNote: { color: "#75857C", textAlign: "center", fontSize: 10, marginTop: 12 },
  pttDock: { minHeight: 116, marginHorizontal: -20, paddingHorizontal: 21, paddingTop: 10, paddingBottom: 10, flexDirection: "row", alignItems: "center", justifyContent: "space-between", borderTopWidth: 1, borderTopColor: "#D9E3DA", backgroundColor: "#FFFFFF" },
  pttCopy: { flex: 1, paddingRight: 12 },
  pttLabel: { color: "#17231D", fontSize: 12, fontWeight: "800", letterSpacing: 1 },
  pttHint: { color: "#65756D", fontSize: 11, marginTop: 6 },
  pttButton: { width: 88, height: 88, borderRadius: 45, alignItems: "center", justifyContent: "center", borderWidth: 5, borderColor: "#C9E7D3", backgroundColor: "#45B879" },
  pttButtonActive: { backgroundColor: "#F1C66D", borderColor: "#E9D6A8", transform: [{ scale: 0.96 }] },
  mic: { width: 22, height: 28, alignItems: "center", marginBottom: 2 },
  micCapsule: { width: 12, height: 17, borderRadius: 6, backgroundColor: "#103C2A" },
  micArc: { position: "absolute", top: 8, width: 21, height: 13, borderWidth: 2, borderTopWidth: 0, borderColor: "#103C2A", borderBottomLeftRadius: 12, borderBottomRightRadius: 12 },
  micStem: { width: 2, height: 5, backgroundColor: "#103C2A" },
  micBase: { width: 11, height: 2, borderRadius: 1, backgroundColor: "#103C2A" },
  micActive: { backgroundColor: "#483919" },
  pttButtonText: { color: "#103C2A", fontSize: 10, fontWeight: "900", letterSpacing: 1.2 },
  pttButtonTextActive: { color: "#483919" },
});

export function ProfileSheet({
  visible,
  onClose,
  onSignOut,
}: {
  visible: boolean;
  onClose: () => void;
  onSignOut: () => void;
}) {
  const t = useTheme();
  const name = useCrewStore((s) => s.displayName);
  const church = useCrewStore((s) => s.churchName);
  const [pages, setPages] = useState(true);
  const [wifi, setWifi] = useState(true);
  return (
    <Modal
      visible={visible}
      transparent
      animationType="slide"
      onRequestClose={onClose}
    >
      <Pressable style={styles.scrim} onPress={onClose} />
      <View style={[styles.sheet, { backgroundColor: t.background }]}>
        <View style={[styles.grabber, { backgroundColor: t.border }]} />
        <View style={styles.profile}>
          <Text
            style={[
              styles.avatar,
              { color: t.text, backgroundColor: t.surfaceRaised },
            ]}
          >
            {name
              .split(" ")
              .map((part) => part[0])
              .join("")}
          </Text>
          <View>
            <Text style={[styles.profileHeading, { color: t.text }]}>
              {name}
            </Text>
            <Muted>{church} · Sample account</Muted>
          </View>
        </View>
        <Card>
          <SettingRow
            title="Pages"
            detail="Receive team pages"
            value={pages}
            onChange={setPages}
          />
          <SettingRow
            title="Wi-Fi check-in"
            detail="Check in on church Wi-Fi"
            value={wifi}
            onChange={setWifi}
          />
        </Card>
        <Card>
          <SectionTitle title="Tools" />
          <Text style={[styles.body, { color: t.text }]}>
            Tally · Boards · Activity
          </Text>
        </Card>
        <ActionButton
          title="Sign out of sample"
          onPress={onSignOut}
          secondary
        />
      </View>
    </Modal>
  );
}

function SettingRow({
  title,
  detail,
  value,
  onChange,
}: {
  title: string;
  detail: string;
  value: boolean;
  onChange: (value: boolean) => void;
}) {
  const t = useTheme();
  return (
    <View style={styles.setting}>
      <View style={{ flex: 1 }}>
        <Text style={[styles.label, { color: t.text }]}>{title}</Text>
        <Muted>{detail}</Muted>
      </View>
      <Switch
        value={value}
        onValueChange={onChange}
        trackColor={{ true: t.success }}
      />
    </View>
  );
}

function Stat({
  t,
  label,
  value,
}: {
  t: ReturnType<typeof useTheme>;
  label: string;
  value: string;
}) {
  return (
    <View style={styles.stat}>
      <Text style={[styles.statValue, { color: t.text }]}>{value}</Text>
      <Text style={[styles.meta, { color: t.muted }]}>{label}</Text>
    </View>
  );
}

function PlanRow({
  item,
  active,
  last = false,
}: {
  item: string;
  active: boolean;
  last?: boolean;
}) {
  const t = useTheme();
  return (
    <View
      style={[
        styles.plan,
        { borderBottomColor: t.border },
        last && styles.planLast,
      ]}
    >
      <View style={styles.planRail}>
        <View
          style={[
            styles.planDot,
            { backgroundColor: active ? t.success : t.border },
          ]}
        />
        {!last ? <View style={[styles.planLine, { backgroundColor: t.border }]} /> : null}
      </View>
      <Text
        style={[
          styles.body,
          styles.planLabel,
          { color: active ? t.text : t.muted, fontWeight: active ? "700" : "500" },
        ]}
      >
        {item}
      </Text>
      {active ? (
        <View style={[styles.nowPill, { backgroundColor: t.surfaceRaised }]}>
          <Text style={[styles.nowText, { color: t.success }]}>NOW</Text>
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  connect: {
    flexGrow: 1,
    justifyContent: "center",
    paddingTop: 40,
    paddingBottom: 40,
  },
  homeScroll: { paddingHorizontal: 20, paddingBottom: 28, gap: 16 },
  serviceHero: {
    minHeight: 260,
    overflow: "hidden",
    borderRadius: 28,
    padding: 22,
    gap: 10,
  },
  heroTop: { gap: 13, zIndex: 1 },
  heroChurch: { flexDirection: "row", alignItems: "center", gap: 8 },
  heroStatusDot: { height: 8, width: 8, borderRadius: 4 },
  heroStatus: { fontSize: 13, fontWeight: "600" },
  heroService: { fontSize: 11, fontWeight: "700", letterSpacing: 1.05 },
  heroEyebrow: { marginTop: 12, fontSize: 11, fontWeight: "800", letterSpacing: 1.25 },
  heroTitle: { fontSize: 36, lineHeight: 39, fontWeight: "700", letterSpacing: -0.9, zIndex: 1 },
  heroDivider: { height: StyleSheet.hairlineWidth, marginTop: 2 },
  heroBottom: { flexDirection: "row", alignItems: "center", gap: 8, zIndex: 1 },
  heroNextMark: { width: 3, height: 16, borderRadius: 2, backgroundColor: "#B9E28D" },
  heroNext: { fontSize: 10, fontWeight: "800", letterSpacing: 1 },
  heroNextItem: { marginLeft: "auto", fontSize: 14, fontWeight: "600" },
  heroOrb: { position: "absolute", width: 180, height: 180, borderWidth: 28, borderRadius: 90, top: 74, right: -83, opacity: 0.65 },
  dayCard: { borderWidth: StyleSheet.hairlineWidth, borderRadius: 22, padding: 17, gap: 15 },
  dayHeading: { flexDirection: "row", alignItems: "center", justifyContent: "space-between", gap: 8 },
  homeSectionTitle: { fontSize: 20, lineHeight: 25, fontWeight: "700", letterSpacing: -0.35 },
  daySubhead: { marginTop: 3, fontSize: 13 },
  checkInPill: { paddingHorizontal: 10, paddingVertical: 7, borderRadius: 20 },
  checkInText: { fontSize: 9, fontWeight: "800", letterSpacing: 0.7 },
  dayDivider: { height: StyleSheet.hairlineWidth },
  pageAlert: { borderRadius: 22, padding: 15, gap: 13 },
  pageAlertTop: { flexDirection: "row", alignItems: "flex-start", gap: 12 },
  pageAlertIcon: { width: 32, height: 32, borderRadius: 11, alignItems: "center", justifyContent: "center" },
  pageAlertIconText: { fontSize: 18, fontWeight: "800" },
  pageAlertCopy: { flex: 1, gap: 5, paddingTop: 2 },
  pageAlertEyebrow: { fontSize: 10, fontWeight: "800", letterSpacing: 0.75 },
  pageAlertText: { fontSize: 15, lineHeight: 21, fontWeight: "600" },
  acknowledge: { minHeight: 42, borderRadius: 13, paddingHorizontal: 13, flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  acknowledgeText: { fontSize: 14, fontWeight: "600" },
  acknowledgeArrow: { fontSize: 23, lineHeight: 25 },
  sectionHeadingRow: { flexDirection: "row", alignItems: "baseline", justifyContent: "space-between", paddingHorizontal: 2, marginTop: 4 },
  planCount: { fontSize: 12, fontWeight: "600" },
  scheduleCard: { borderWidth: StyleSheet.hairlineWidth, borderRadius: 22, paddingHorizontal: 16, paddingVertical: 4 },
  messageCard: { borderWidth: StyleSheet.hairlineWidth, borderRadius: 22, padding: 15, flexDirection: "row", alignItems: "flex-start", gap: 12 },
  messageAvatar: { width: 38, height: 38, borderRadius: 19, alignItems: "center", justifyContent: "center" },
  messageAvatarText: { fontSize: 12, fontWeight: "700" },
  messageCopy: { flex: 1, gap: 5 },
  messageHeading: { flexDirection: "row", alignItems: "center", justifyContent: "space-between" },
  messageName: { fontSize: 14, fontWeight: "700" },
  messageTime: { fontSize: 11 },
  messageBody: { fontSize: 14, lineHeight: 20 },
  connectBrand: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    marginBottom: 16,
  },
  brandMark: {
    width: 18,
    height: 18,
    borderRadius: 5,
    transform: [{ rotate: "45deg" }],
  },
  brandText: { fontSize: 14, fontWeight: "800", letterSpacing: 2 },
  connectTitle: {
    fontSize: 36,
    fontWeight: "800",
    lineHeight: 42,
    marginBottom: 8,
  },
  demoBlock: { gap: 10, marginTop: 10 },
  input: {
    minHeight: 48,
    borderWidth: 1,
    borderRadius: 13,
    paddingHorizontal: 14,
    fontSize: 15,
  },
  avatar: {
    width: 40,
    height: 40,
    borderRadius: 20,
    textAlign: "center",
    textAlignVertical: "center",
    overflow: "hidden",
    fontSize: 14,
    lineHeight: 40,
    fontWeight: "800",
  },
  statusDot: { height: 8, width: 8, borderRadius: 4 },
  statusText: { fontSize: 13, fontWeight: "600" },
  featureTitle: { fontSize: 23, lineHeight: 29, fontWeight: "700" },
  body: { fontSize: 15, lineHeight: 22 },
  statRow: { flexDirection: "row", justifyContent: "space-between", gap: 8 },
  stat: { flex: 1, gap: 4 },
  statValue: { fontSize: 14, fontWeight: "700" },
  meta: { fontSize: 11, lineHeight: 16 },
  plan: { minHeight: 52, borderBottomWidth: StyleSheet.hairlineWidth, flexDirection: "row", alignItems: "center", gap: 11 },
  planLast: { borderBottomWidth: 0 },
  planRail: { width: 10, height: 30, alignItems: "center", justifyContent: "center" },
  planDot: { width: 8, height: 8, borderRadius: 4, zIndex: 1 },
  planLine: { position: "absolute", width: 1, height: 23, top: 19 },
  planLabel: { flex: 1, fontSize: 14, lineHeight: 20 },
  nowPill: { paddingHorizontal: 8, paddingVertical: 5, borderRadius: 20 },
  nowText: { fontSize: 9, fontWeight: "800", letterSpacing: 0.6 },
  channelRow: {
    flexDirection: "row",
    gap: 8,
    paddingHorizontal: 18,
    paddingBottom: 10,
  },
  chip: {
    paddingVertical: 8,
    paddingHorizontal: 12,
    borderRadius: 99,
    borderWidth: 1,
  },
  chipText: { fontSize: 12, fontWeight: "600" },
  messages: {
    padding: 18,
    paddingTop: 4,
    paddingBottom: 12,
    gap: 10,
    flexGrow: 1,
  },
  message: {
    maxWidth: "86%",
    borderWidth: 1,
    borderRadius: 16,
    padding: 12,
    gap: 6,
  },
  composer: {
    borderTopWidth: 1,
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    padding: 12,
  },
  messageInput: {
    flex: 1,
    minHeight: 44,
    borderWidth: 1,
    borderRadius: 22,
    paddingHorizontal: 15,
  },
  send: {
    minHeight: 42,
    borderRadius: 22,
    justifyContent: "center",
    paddingHorizontal: 15,
  },
  sendText: { fontWeight: "700" },
  progress: { height: 8, borderRadius: 8, overflow: "hidden" },
  progressFill: { height: 8, borderRadius: 8 },
  checkItem: {
    minHeight: 46,
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    borderBottomWidth: StyleSheet.hairlineWidth,
  },
  checkMark: { width: 22, fontSize: 20, fontWeight: "700" },
  fileRow: {
    minHeight: 62,
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    borderBottomWidth: StyleSheet.hairlineWidth,
    paddingVertical: 8,
  },
  fileIcon: {
    width: 44,
    height: 44,
    borderRadius: 12,
    alignItems: "center",
    justifyContent: "center",
  },
  fileIconText: { fontSize: 10, fontWeight: "800" },
  label: { fontSize: 14, fontWeight: "600" },
  arrow: { fontSize: 28 },
  channel: {
    minHeight: 58,
    flexDirection: "row",
    alignItems: "center",
    borderWidth: 1,
    borderRadius: 13,
    padding: 12,
  },
  scrim: { flex: 1, backgroundColor: "#0008" },
  sheet: {
    borderTopLeftRadius: 22,
    borderTopRightRadius: 22,
    paddingHorizontal: 18,
    paddingTop: 10,
    paddingBottom: 34,
    gap: 14,
  },
  grabber: {
    width: 36,
    height: 4,
    borderRadius: 2,
    alignSelf: "center",
    marginBottom: 4,
  },
  profile: { flexDirection: "row", alignItems: "center", gap: 12 },
  profileHeading: { fontSize: 17, fontWeight: "700" },
  setting: {
    minHeight: 56,
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
  },
});
