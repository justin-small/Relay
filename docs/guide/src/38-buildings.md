# Buildings {#buildings}

One Relay serves one church and the buildings on its campus, such as a main
sanctuary, a youth sanctuary and a fellowship hall. Every Relay starts with one
building, named after your church. While there is only one, Relay shows no
building choices.

## Add a building

You need the Owner or Admin role.

1. Open the **Screens** page from the menu.
2. Click **Add a building**, type its name and confirm. A list of your
   buildings appears, with how many places and pieces of equipment each has.

To change the church's name, type it in **Church name** and click **Save name**.
Next to each building, **Rename** changes its name.

## Put things in a building

Everything starts in the first building. Move what belongs elsewhere:

- **Places.** On the **Screens** page, pick the building for a place. Its
  screens, gear and racks move with it.
- **New places.** Choose a building in the filter at the top of the **Screens**
  page, then click **Add place**.
- **Equipment.** Choose the building on the equipment's own page, in its
  settings. This works for Blackmagic devices, audio mixers, NDI Bridge machines,
  DMX universes, lighting programs and cue pages, ProPresenter computers, OBS and
  REAPER computers, and Talkback lanes. Save a new one first. **Whole church**
  means it belongs to no one building.

Once you have two buildings, those pages also have **Show building** at the top,
to list one building's equipment only.

## Captions in each building

Every building can caption at the same time, each with its own audio and
languages. Once you have two buildings, the **Session health** page lists
**Captions in each building**, with each one's **Start**, **Stop**, cost so far,
viewer link and QR code.

The first building is set up on the usual captions pages, and its viewer link
and QR codes do not change. For each other building, open **Set up and
recordings**:

1. Choose its **Audio lane**. It cannot start until it has one.
2. Tick its **Languages**. None are on until you tick them.
3. Tick the **schedules** that start and stop it.

Keys, models, the blocklist and the recording settings are shared by the whole
church. Each building's recordings are listed under it. OBS and REAPER follow
the first building's Start and Stop only.

**What else shows which building.** A panel shows the captions of the building
it is placed in on the **Screens** page. A board shows those of its place's
building. A saved overlay has a **Building** choice. A TV or phone uses the
building's viewer link. An automation rule that starts or stops captions can
name a building.

**Cost and computer.** All buildings share this computer's 32 audio lanes, and
each building's transcription and translation is charged separately. See
[Offline captions](#offline-captions) for running offline in two buildings.

## Give someone a role in one building

Each person has one **Church-wide role**. It works in every building. You can
also give them a higher role in one building. This only adds. It never takes
anything away.

You need permission to manage users, and at least two buildings.

1. Open the **Users** page and click **Edit** on the person.
2. Next to **Role in** and the building's name, choose **Viewer**, **Operator**
   or **Admin**.
3. Click **Save**. The list shows the extra role under their church-wide role,
   such as "Operator in Youth Sanctuary".

A building role works for that building's captions, Blackmagic devices, audio
mixers, DMX looks, lighting cues and ProPresenter control. Everything else
still needs the church-wide role. That includes users, settings and the network.
A building role does not open the admin pages for someone whose church-wide role
cannot.

API keys and commands follow the same roles as their owner. The phone app lists
your buildings in your profile, with your role in each.

## Remove a building

Click **Remove** next to the building. If it still has places or equipment,
Relay asks which building to move them to.

## ProPresenter and Planning Center in each building

**Planning Center.** One connection serves every building. On the **Planning
Center** page, under **Connection**, pick a building in **Building** and tick
the service types it follows. **Whole church** is the list used by any building
that has ticked none of its own.

**ProPresenter.** On ProPresenter's **Settings** page, add each building's
computer and choose its **Building**. A panel in that building shows that
computer's lyrics and timers. A panel takes its building from its place on the
**Screens** page. A building with no computer of its own shows the primary
computer. The **Control**, **Songs** and **Slide view and lobby** pages, signage
and slide tags work with the primary computer only.
