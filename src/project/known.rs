//! The prelude operations the compiler knows by name: one table of what
//! each does that its signature doesn't say. The checker reads it for the
//! `alloc` effect, the effect pass for the destructors a call may run, and
//! the chain code of every stage for sources, steps and consumers.
//!
//! A test checks the table against the prelude's declarations, so an entry
//! can't name an operation the prelude doesn't declare, and a chain operation the prelude
//! declares can't be left out.

/// An operation's place in a transformation chain (03 §09.04).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Chain {
    /// Not part of a chain.
    None,
    /// Makes a `Sequence` from a collection or text.
    Source,
    /// Gives a new collection, or sequence, of the elements.
    Step,
    /// Ends a chain.
    Consumer,
}

/// The check a call makes of its index argument before the operation's
/// body runs, so an abort names the caller's line (04 §11.02).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IndexCheck {
    /// The operation takes no index, or checks nothing.
    None,
    /// The index is at most the length: `insert` may append.
    AtMostLength,
    /// The index is below the length.
    BelowLength,
}

/// What an operation of `Table` is to a sorted table (02 §07.02.06).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SortedRole {
    /// It works on any table, and keeps a sorted table's order.
    Any,
    /// It would put a sorted table's rows out of order, so a sorted table
    /// refuses it (T0089).
    Unsorts,
    /// It needs a sorted table: it places or finds a row by its key (T0091).
    Keyed,
    /// `Keyed`, and its second argument is the key or a prefix of it.
    Lookup,
}

/// A call `symbol.inspect` lists for a function as a thread's start or
/// a lock's acquisition (03 §10.01).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThreadSite {
    None,
    Spawn,
    Lock,
}

/// One compiler-known operation, `ty.name`.
#[derive(Clone, Copy, Debug)]
pub struct Known {
    pub ty: &'static str,
    pub name: &'static str,
    /// The call has the `alloc` effect (02 §07.06).
    pub allocates: bool,
    /// The call has the `block` effect: it may wait (03 §09.03).
    pub blocks: bool,
    /// The call has the `unsafe` effect and is made only inside an
    /// `unsafe` block (02 §06.06).
    pub is_unsafe: bool,
    /// The call runs its first argument, a closure, on another thread,
    /// which may outlive the caller: the closure holds no borrow (03 §10.01).
    pub on_a_thread: bool,
    /// The call calls its function argument once, so a closure that can
    /// be called only once may be passed for its `Fn` bound (03 §09.02).
    pub calls_once: bool,
    /// The call keeps its other arguments in its receiver, which holds
    /// their borrows until the function that has the receiver ends
    /// (`Scope.spawn`, 03 §10.01).
    pub stores_into_receiver: bool,
    /// The call may destroy elements of the collection it is passed, so a
    /// destructor of the element type runs in it.
    pub drops_elements: bool,
    /// The call passes its function argument references valid only for
    /// that call (02 §07.03 "Callbacks").
    pub calls_back: bool,
    /// A consumer that may stop before its last element, so the elements
    /// it never reaches are destroyed after it (03 §09.04.02).
    pub stops_early: bool,
    pub site: ThreadSite,
    /// A `parallel for` may iterate over its result: its length is known
    /// before the loop (03 §10.02).
    pub parallel_source: bool,
    pub chain: Chain,
    /// What the call checks of the index, its second argument.
    pub index: IndexCheck,
    /// Whether `prelude.srd` declares it. `Box`'s constructors are built
    /// into the checker instead (02 §07.06).
    pub declared: bool,
    /// A `Table` operation that acts on a whole table of a union, picking
    /// or visiting its sub-tables itself (02 §07.01).
    pub whole_union: bool,
    pub sorted: SortedRole,
    /// The call reads an asset the manifest lists, named by its string
    /// literal argument (02 §08.02.03): the checker checks the name, and
    /// the program carries the file's bytes.
    pub reads_asset: bool,
}

impl Known {
    const fn alloc(mut self) -> Self {
        self.allocates = true;
        self
    }

    const fn thread(mut self) -> Self {
        self.on_a_thread = true;
        self.calls_once = true;
        self.site = ThreadSite::Spawn;
        self
    }

    const fn once(mut self) -> Self {
        self.calls_once = true;
        self
    }

    /// A scoped thread's start: called once, kept in the scope.
    const fn scoped(mut self) -> Self {
        self.calls_once = true;
        self.stores_into_receiver = true;
        self.site = ThreadSite::Spawn;
        self
    }

    /// A lock's acquisition; `block` unless it is a `try` form.
    const fn locks(mut self, waits: bool) -> Self {
        self.blocks = waits;
        self.site = ThreadSite::Lock;
        self
    }

    const fn parallel(mut self) -> Self {
        self.parallel_source = true;
        self
    }

    const fn unsafe_op(mut self) -> Self {
        self.is_unsafe = true;
        self
    }

    const fn block(mut self) -> Self {
        self.blocks = true;
        self
    }

    const fn callback(mut self) -> Self {
        self.calls_back = true;
        self
    }

    const fn stops(mut self) -> Self {
        self.stops_early = true;
        self
    }

    const fn drops(mut self) -> Self {
        self.drops_elements = true;
        self
    }

    const fn asset(mut self) -> Self {
        self.reads_asset = true;
        self
    }

    const fn source(mut self) -> Self {
        self.chain = Chain::Source;
        self
    }

    const fn step(mut self) -> Self {
        self.chain = Chain::Step;
        self
    }

    const fn consumer(mut self) -> Self {
        self.chain = Chain::Consumer;
        self
    }

    const fn index_at_most(mut self) -> Self {
        self.index = IndexCheck::AtMostLength;
        self
    }

    const fn index_below(mut self) -> Self {
        self.index = IndexCheck::BelowLength;
        self
    }

    const fn built_in(mut self) -> Self {
        self.declared = false;
        self
    }

    const fn whole_union(mut self) -> Self {
        self.whole_union = true;
        self
    }

    const fn unsorts(mut self) -> Self {
        self.sorted = SortedRole::Unsorts;
        self
    }

    const fn keyed(mut self) -> Self {
        self.sorted = SortedRole::Keyed;
        self
    }

    const fn lookup(mut self) -> Self {
        self.sorted = SortedRole::Lookup;
        self
    }
}

const fn op(ty: &'static str, name: &'static str) -> Known {
    Known {
        ty,
        name,
        allocates: false,
        blocks: false,
        is_unsafe: false,
        on_a_thread: false,
        calls_once: false,
        stores_into_receiver: false,
        drops_elements: false,
        calls_back: false,
        stops_early: false,
        site: ThreadSite::None,
        parallel_source: false,
        chain: Chain::None,
        index: IndexCheck::None,
        declared: true,
        whole_union: false,
        sorted: SortedRole::Any,
        reads_asset: false,
    }
}

/// Every operation the compiler knows something about, by type.
///
/// A step of `Slice` or `Vec` allocates because it builds a collection; a
/// fused chain's steps don't (`effects::fusion`).
/// `Vec.filter` keeps its elements in place. A `Sequence` step is lazy.
pub const KNOWN: &[Known] = &[
    // The only ways to build a box.
    op("Box", "new").alloc().built_in(),
    op("Box", "newIn").alloc().built_in(),
    op("Box", "tryNew").alloc().built_in(),
    op("Box", "tryNewIn").alloc().built_in(),
    // The standard library's own memory.
    op("RawBuffer", "resize").alloc(),
    op("RawShared", "new").alloc(),
    op("Rc", "new").alloc(),
    op("Arc", "new").alloc(),
    op("RawShared", "tryAllocate").alloc(),
    op("Rc", "tryNew").alloc(),
    op("Arc", "tryNew").alloc(),
    op("Thread", "spawn").thread(),
    op("Thread", "spawnWithStack").thread(),
    op("Thread", "scope").once(),
    op("Scope", "spawn").scoped(),
    op("Scope", "spawnWithStack").scoped(),
    op("RawThread", "new").alloc(),
    op("RawThread", "join").block(),
    op("RawCell", "wait").block(),
    // The raw pointer operations the checker can't vouch for.
    op("Pointer", "read").unsafe_op(),
    op("Pointer", "offset").unsafe_op(),
    op("Pointer", "cast").unsafe_op(),
    op("PointerMut", "read").unsafe_op(),
    op("PointerMut", "write").unsafe_op(),
    op("PointerMut", "offset").unsafe_op(),
    op("PointerMut", "cast").unsafe_op(),
    op("Mutex", "lock").locks(true),
    op("Mutex", "tryLock").locks(false),
    op("RwLock", "read").locks(true),
    op("RwLock", "write").locks(true),
    op("RwLock", "tryRead").locks(false),
    op("RwLock", "tryWrite").locks(false),
    op("RawShared", "destroy").drops(),
    op("Slice", "map").alloc().step().callback(),
    op("Slice", "filter").alloc().step().callback(),
    op("Slice", "zip").alloc().step(),
    op("Slice", "zipMut").alloc().step(),
    op("Slice", "enumerate").alloc().step(),
    op("Slice", "fold").consumer().callback(),
    op("Slice", "tryFold").consumer().callback().stops(),
    op("Slice", "tryForEach").consumer().callback().stops(),
    op("Slice", "find").consumer().callback().stops(),
    op("Slice", "any").consumer().callback().stops(),
    op("Slice", "all").consumer().callback().stops(),
    op("Slice", "count").consumer(),
    op("Slice", "sum").consumer(),
    op("Slice", "sequence").source().parallel(),
    op("Sequence", "unfold").source(),
    op("Slice", "sequenceMut").source().parallel(),
    op("Slice", "chunks").source().parallel(),
    op("Slice", "chunksMut").source().parallel(),
    op("Slice", "windows").source(),
    op("Slice", "groupBy").source(),
    op("Vec", "withCapacity").alloc(),
    op("Vec", "from").alloc(),
    op("Vec", "push").alloc(),
    op("Vec", "tryPush").alloc(),
    op("Vec", "insert").alloc().index_at_most(),
    op("Vec", "tryInsert").alloc().index_at_most(),
    op("Vec", "remove").index_below(),
    op("Vec", "swapRemove").index_below(),
    op("Vec", "reserve").alloc(),
    op("Vec", "tryReserve").alloc(),
    op("Vec", "extend").alloc(),
    op("Vec", "tryExtend").alloc(),
    op("Vec", "clear").drops(),
    op("Vec", "retain").drops().callback(),
    op("Vec", "sortBy").callback(),
    op("Vec", "map").alloc().step().callback(),
    op("Vec", "filter").drops().step().callback(),
    op("Vec", "zip").alloc().drops().step(),
    op("Vec", "enumerate").alloc().step(),
    op("Vec", "fold").consumer().callback(),
    op("Vec", "tryFold").drops().consumer().callback().stops(),
    op("Vec", "tryForEach")
        .drops()
        .consumer()
        .callback()
        .stops(),
    op("Vec", "find").drops().consumer().callback().stops(),
    op("Vec", "any").drops().consumer().callback().stops(),
    op("Vec", "all").drops().consumer().callback().stops(),
    op("Vec", "count").drops().consumer(),
    op("Vec", "sum").consumer(),
    op("Vec", "collect").alloc().consumer(),
    op("Vec", "drain").source(),
    // 02 §07.06.16: the operations that grow a deque, a heap or a bit set,
    // and the ones that destroy their elements.
    op("Deque", "withCapacity").alloc(),
    op("Deque", "pushBack").alloc(),
    op("Deque", "pushFront").alloc(),
    op("Deque", "clear").drops(),
    op("PriorityQueue", "withCapacity").alloc(),
    op("PriorityQueue", "push").alloc(),
    op("PriorityQueue", "clear").drops(),
    op("BitSet", "insert").alloc(),
    op("BitSet", "union").alloc(),
    op("String", "from").alloc(),
    op("String", "push").alloc(),
    op("String", "tryPush").alloc(),
    op("String", "fromUtf8Lossy").alloc(),
    op("Asset", "bytes").asset(),
    op("String", "bytes").source(),
    op("String", "chars").source(),
    op("String", "split").source(),
    op("String", "lines").source(),
    op("Table", "new").whole_union(),
    op("Table", "len").whole_union(),
    op("Table", "clear").whole_union(),
    op("Table", "push").alloc().whole_union().unsorts(),
    op("Table", "pushHandle").alloc().unsorts(),
    op("Table", "tryPush").alloc().whole_union().unsorts(),
    op("Table", "tryPushHandle").alloc().unsorts(),
    op("Table", "insert").alloc().index_at_most().unsorts(),
    op("Table", "tryInsert").alloc().index_at_most().unsorts(),
    op("Table", "remove").index_below(),
    op("Table", "swapRemove").index_below().unsorts(),
    op("Table", "sortBy").unsorts().callback(),
    op("Table", "retain").callback(),
    op("Table", "reserve").alloc(),
    op("Table", "tryReserve").alloc(),
    op("Table", "extend").alloc().unsorts(),
    op("Table", "tryExtend").alloc().unsorts(),
    op("Table", "extendRows").alloc().unsorts(),
    op("Table", "tryExtendRows").alloc().unsorts(),
    op("Table", "add").alloc().keyed(),
    op("Table", "tryAdd").alloc().keyed(),
    op("Table", "addHandle").alloc().keyed(),
    op("Table", "tryAddHandle").alloc().keyed(),
    op("Table", "find").lookup(),
    op("Table", "range").lookup(),
    op("Table", "rows").source().parallel(),
    op("Table", "rowsMut").source().parallel(),
    op("Sequence", "map").step(),
    op("Sequence", "filter").drops().step(),
    op("Sequence", "zip").drops().step(),
    op("Sequence", "enumerate").step(),
    op("Sequence", "takeWhile").drops().step(),
    op("Sequence", "fold").consumer(),
    op("Sequence", "tryFold").drops().consumer().stops(),
    op("Sequence", "tryForEach").drops().consumer().stops(),
    op("Sequence", "forEach").consumer(),
    op("Sequence", "find").drops().consumer().stops(),
    op("Sequence", "any").drops().consumer().stops(),
    op("Sequence", "all").drops().consumer().stops(),
    op("Sequence", "count").drops().consumer(),
    op("Sequence", "sum").consumer(),
    op("Sequence", "collect").consumer(),
    op("Sequence", "first").drops().consumer().stops(),
    op("Sequence", "last").drops().consumer(),
    op("Sequence", "contains").drops().consumer().stops(),
    op("Sequence", "min").drops().consumer(),
    op("Sequence", "max").drops().consumer(),
];

/// Whether `Table.name` acts on a whole table of a union (02 §07.01).
pub fn acts_on_whole_union_table(name: &str) -> bool {
    known("Table", name).is_some_and(|known| known.whole_union)
}

/// What `Table.name` is to a sorted table (02 §07.02.06).
pub fn sorted_role(name: &str) -> SortedRole {
    known("Table", name).map_or(SortedRole::Any, |known| known.sorted)
}

/// The entry of `ty.name`, if the compiler knows the operation.
/// Whether `ty.name` reads an asset (02 §08.02.03).
pub fn reads_asset(ty: &str, name: &str) -> bool {
    known(ty, name).is_some_and(|known| known.reads_asset)
}

pub fn known(ty: &str, name: &str) -> Option<&'static Known> {
    KNOWN
        .iter()
        .find(|known| known.ty == ty && known.name == name)
}

/// The entry of an operation written `Vec.push`, as a method's symbol is.
pub fn known_qualified(qualified: &str) -> Option<&'static Known> {
    let (ty, name) = qualified.split_once('.')?;
    known(ty, name)
}

/// The place of `ty.name` in a chain; `Chain::None` for any other name.
pub fn chain_role(ty: &str, name: &str) -> Chain {
    known(ty, name).map_or(Chain::None, |known| known.chain)
}

/// What a call of `ty.name` checks of its index before the body runs.
pub fn index_check(ty: &str, name: &str) -> IndexCheck {
    known(ty, name).map_or(IndexCheck::None, |known| known.index)
}

/// An operation of `RawBuffer`: the standard library's own memory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BufferOp {
    Empty,
    EmptyIn,
    EmptyLike,
    Scratch,
    FreeScratch,
    Resize,
    TryResize,
    Free,
    Read,
    Write,
    WriteText,
    WriteFloat,
    WriteFixed,
    Shift,
    At,
    AtMut,
    Slice,
    SliceMut,
}

/// An operation of `RawTable`: whole rows in a table's columns.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TableOp {
    Read,
    Write,
    Shift,
    Resize,
    TryResize,
    Destroy,
    /// Row `i`'s key columns against a key or a prefix of it (02 §07.02.06).
    CompareKey,
    /// Row `i`'s key columns against a whole row's.
    CompareRow,
    /// Whether the row type is declared `@sorted`.
    IsSorted,
}

/// An operation of `RawHandles`: a table's handle bookkeeping.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HandlesOp {
    Empty,
    Push,
    Issue,
    Find,
    InsertAt,
    RemoveAt,
    SwapRemoveAt,
    Permute,
    Clear,
}

/// An operation of `RawShared`: the block a shared owner holds, with its
/// strong count, its weak count and its value (02 §06.04). The `add` and
/// `sub` forms and `compareStrong` are atomic and give the old count; the
/// reads are atomic too, the `set` forms are plain stores.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SharedOp {
    New,
    Get,
    GetMut,
    Strong,
    Weak,
    SetStrong,
    SetWeak,
    AddStrong,
    SubStrong,
    AddWeak,
    SubWeak,
    CompareStrong,
    Take,
    Destroy,
    Free,
    Empty,
    TryAllocate,
    Init,
}

/// `RawCell`'s operations (02 §06.04): its value is reached through `&Self`
/// for reading and writing alike.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CellOp {
    New,
    Get,
    GetMut,
    GetMutThrough,
    Through,
    Replace,
    Load,
    Store,
    Swap,
    CompareSwap,
    FetchAdd,
    FetchSub,
    FetchAnd,
    FetchOr,
    Wait,
    Wake,
}

/// `RawThread`'s operations (03 §10.01): a thread's result block, the
/// thread's start, its result stored, the wait for it, and the count of
/// cores.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThreadOp {
    New,
    Start,
    Put,
    Join,
    Cores,
}

/// `RawProcess`'s operations (02 §07.06.10): the process's arguments and
/// environment variables, a byte at a time, its end, and the children it
/// starts (02 §07.06.24).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProcessOp {
    ArgCount,
    ArgLength,
    ArgByte,
    HasVar,
    VarLength,
    VarByte,
    Entropy,
    End,
    CommandBegin,
    CommandArgument,
    CommandVariable,
    CommandFolder,
    Start,
    Pipe,
    PipeRead,
    PipeBuffered,
    PipeWrite,
    PipeClose,
    PipeMove,
    Drain,
    Wait,
    Kill,
    Release,
    Executable,
}

/// `RawConsole`'s operations (02 §07.06.09): standard input a byte at a
/// time, standard output a byte at a time, and standard error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConsoleOp {
    ReadByte,
    Buffered,
    WriteByte,
    Flush,
    Error,
}

/// `RawFile`'s operations (02 §07.06.21, 02 §07.06.23): files by handle,
/// a byte at a time, the kind of the last failure, and what a path is,
/// its size and time, folders, and the names a listing keeps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileOp {
    Open,
    ReadByte,
    WriteByte,
    Seek,
    Position,
    Flush,
    Sync,
    Close,
    Rename,
    Remove,
    LastError,
    System,
    Kind,
    Size,
    Modified,
    MakeFolder,
    RemoveFolder,
    SetPermissions,
    List,
    Current,
    Canonical,
    NameLength,
    NameByte,
}

/// `RawClock`'s operations (02 §07.06.20): the monotonic and the system
/// clock in nanoseconds, and a sleep.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClockOp {
    Monotonic,
    System,
    Sleep,
}

/// `RawNet`'s operations (02 §07.06.19): a lookup by the system's
/// resolver, and the addresses it found, a byte at a time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetOp {
    Lookup,
    Count,
    AddressLength,
    AddressByte,
}

/// `Mem`'s operations on a writable place (02 §06.01.03).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemOp {
    /// Puts a value in the place and gives the old one back.
    Replace,
}

/// `Math`'s float functions and `abs` (02 §07.06.11). `Floor` to `Abs`
/// give the same bits on every target; the others are the C library's.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MathOp {
    Sqrt,
    Floor,
    Ceil,
    Round,
    Trunc,
    Abs,
    Pow,
    Exp,
    Log,
    Log2,
    Log10,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Atan2,
    Hypot,
    Pi,
    E,
    Tau,
}

impl MathOp {
    /// The C library's function for a float of `bits` bits, for an
    /// operation that calls one.
    pub fn c_function(self, bits: u8) -> Option<&'static str> {
        let (double, single) = match self {
            MathOp::Sqrt => ("sqrt", "sqrtf"),
            MathOp::Floor => ("floor", "floorf"),
            MathOp::Ceil => ("ceil", "ceilf"),
            MathOp::Round => ("round", "roundf"),
            MathOp::Trunc => ("trunc", "truncf"),
            MathOp::Abs => ("fabs", "fabsf"),
            MathOp::Pow => ("pow", "powf"),
            MathOp::Exp => ("exp", "expf"),
            MathOp::Log => ("log", "logf"),
            MathOp::Log2 => ("log2", "log2f"),
            MathOp::Log10 => ("log10", "log10f"),
            MathOp::Sin => ("sin", "sinf"),
            MathOp::Cos => ("cos", "cosf"),
            MathOp::Tan => ("tan", "tanf"),
            MathOp::Asin => ("asin", "asinf"),
            MathOp::Acos => ("acos", "acosf"),
            MathOp::Atan => ("atan", "atanf"),
            MathOp::Atan2 => ("atan2", "atan2f"),
            MathOp::Hypot => ("hypot", "hypotf"),
            MathOp::Pi | MathOp::E | MathOp::Tau => return None,
        };
        Some(if bits == 32 { single } else { double })
    }

    /// The operands it takes: two for `pow`, `atan2` and `hypot`, none for
    /// a constant.
    pub fn arity(self) -> usize {
        match self {
            MathOp::Pow | MathOp::Atan2 | MathOp::Hypot => 2,
            MathOp::Pi | MathOp::E | MathOp::Tau => 0,
            _ => 1,
        }
    }
}

/// The raw pointers' operations (02 §06.06), the same for `Pointer` and
/// `PointerMut`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PointerOp {
    Of,
    Read,
    Write,
    Offset,
    Cast,
}

/// An operation the prelude declares and the compiler implements: the
/// prelude's bodies are written over these (04 §11.02). The interpreter and
/// lowering each `match` on it, so a new one is handled in both.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Primitive {
    Buffer(BufferOp),
    Table(TableOp),
    Handles(HandlesOp),
    Shared(SharedOp),
    Cell(CellOp),
    Thread(ThreadOp),
    Pointer(PointerOp),
    Process(ProcessOp),
    Console(ConsoleOp),
    File(FileOp),
    Net(NetOp),
    Clock(ClockOp),
    Math(MathOp),
    Mem(MemOp),
}

/// Every primitive, with the type and the name the prelude declares it by.
pub const PRIMITIVES: &[(&str, &str, Primitive)] = &[
    ("RawBuffer", "empty", Primitive::Buffer(BufferOp::Empty)),
    ("RawBuffer", "emptyIn", Primitive::Buffer(BufferOp::EmptyIn)),
    (
        "RawBuffer",
        "emptyLike",
        Primitive::Buffer(BufferOp::EmptyLike),
    ),
    ("RawBuffer", "scratch", Primitive::Buffer(BufferOp::Scratch)),
    (
        "RawBuffer",
        "freeScratch",
        Primitive::Buffer(BufferOp::FreeScratch),
    ),
    ("RawBuffer", "resize", Primitive::Buffer(BufferOp::Resize)),
    (
        "RawBuffer",
        "tryResize",
        Primitive::Buffer(BufferOp::TryResize),
    ),
    ("RawBuffer", "free", Primitive::Buffer(BufferOp::Free)),
    ("RawBuffer", "read", Primitive::Buffer(BufferOp::Read)),
    ("RawBuffer", "write", Primitive::Buffer(BufferOp::Write)),
    (
        "RawBuffer",
        "writeText",
        Primitive::Buffer(BufferOp::WriteText),
    ),
    (
        "RawBuffer",
        "writeFloat",
        Primitive::Buffer(BufferOp::WriteFloat),
    ),
    (
        "RawBuffer",
        "writeFixed",
        Primitive::Buffer(BufferOp::WriteFixed),
    ),
    ("RawBuffer", "shift", Primitive::Buffer(BufferOp::Shift)),
    ("RawBuffer", "at", Primitive::Buffer(BufferOp::At)),
    ("RawBuffer", "atMut", Primitive::Buffer(BufferOp::AtMut)),
    ("RawBuffer", "slice", Primitive::Buffer(BufferOp::Slice)),
    (
        "RawBuffer",
        "sliceMut",
        Primitive::Buffer(BufferOp::SliceMut),
    ),
    ("RawTable", "read", Primitive::Table(TableOp::Read)),
    ("RawTable", "write", Primitive::Table(TableOp::Write)),
    ("RawTable", "shift", Primitive::Table(TableOp::Shift)),
    ("RawTable", "resize", Primitive::Table(TableOp::Resize)),
    (
        "RawTable",
        "tryResize",
        Primitive::Table(TableOp::TryResize),
    ),
    ("RawTable", "destroy", Primitive::Table(TableOp::Destroy)),
    (
        "RawTable",
        "compareKey",
        Primitive::Table(TableOp::CompareKey),
    ),
    (
        "RawTable",
        "compareRow",
        Primitive::Table(TableOp::CompareRow),
    ),
    ("RawTable", "isSorted", Primitive::Table(TableOp::IsSorted)),
    ("RawHandles", "empty", Primitive::Handles(HandlesOp::Empty)),
    ("RawHandles", "push", Primitive::Handles(HandlesOp::Push)),
    ("RawHandles", "issue", Primitive::Handles(HandlesOp::Issue)),
    ("RawHandles", "find", Primitive::Handles(HandlesOp::Find)),
    (
        "RawHandles",
        "insertAt",
        Primitive::Handles(HandlesOp::InsertAt),
    ),
    (
        "RawHandles",
        "removeAt",
        Primitive::Handles(HandlesOp::RemoveAt),
    ),
    (
        "RawHandles",
        "swapRemoveAt",
        Primitive::Handles(HandlesOp::SwapRemoveAt),
    ),
    (
        "RawHandles",
        "permute",
        Primitive::Handles(HandlesOp::Permute),
    ),
    ("RawHandles", "clear", Primitive::Handles(HandlesOp::Clear)),
    ("RawShared", "new", Primitive::Shared(SharedOp::New)),
    ("RawShared", "get", Primitive::Shared(SharedOp::Get)),
    ("RawShared", "getMut", Primitive::Shared(SharedOp::GetMut)),
    ("RawShared", "strong", Primitive::Shared(SharedOp::Strong)),
    ("RawShared", "weak", Primitive::Shared(SharedOp::Weak)),
    (
        "RawShared",
        "setStrong",
        Primitive::Shared(SharedOp::SetStrong),
    ),
    ("RawShared", "setWeak", Primitive::Shared(SharedOp::SetWeak)),
    (
        "RawShared",
        "addStrong",
        Primitive::Shared(SharedOp::AddStrong),
    ),
    (
        "RawShared",
        "subStrong",
        Primitive::Shared(SharedOp::SubStrong),
    ),
    ("RawShared", "addWeak", Primitive::Shared(SharedOp::AddWeak)),
    ("RawShared", "subWeak", Primitive::Shared(SharedOp::SubWeak)),
    (
        "RawShared",
        "compareStrong",
        Primitive::Shared(SharedOp::CompareStrong),
    ),
    ("RawShared", "take", Primitive::Shared(SharedOp::Take)),
    ("RawShared", "destroy", Primitive::Shared(SharedOp::Destroy)),
    ("RawShared", "free", Primitive::Shared(SharedOp::Free)),
    ("RawShared", "empty", Primitive::Shared(SharedOp::Empty)),
    (
        "RawShared",
        "tryAllocate",
        Primitive::Shared(SharedOp::TryAllocate),
    ),
    ("RawShared", "init", Primitive::Shared(SharedOp::Init)),
    ("RawThread", "new", Primitive::Thread(ThreadOp::New)),
    ("RawThread", "start", Primitive::Thread(ThreadOp::Start)),
    ("RawThread", "put", Primitive::Thread(ThreadOp::Put)),
    ("RawThread", "join", Primitive::Thread(ThreadOp::Join)),
    ("RawThread", "cores", Primitive::Thread(ThreadOp::Cores)),
    (
        "RawProcess",
        "argCount",
        Primitive::Process(ProcessOp::ArgCount),
    ),
    (
        "RawProcess",
        "argLength",
        Primitive::Process(ProcessOp::ArgLength),
    ),
    (
        "RawProcess",
        "argByte",
        Primitive::Process(ProcessOp::ArgByte),
    ),
    (
        "RawProcess",
        "hasVar",
        Primitive::Process(ProcessOp::HasVar),
    ),
    (
        "RawProcess",
        "varLength",
        Primitive::Process(ProcessOp::VarLength),
    ),
    (
        "RawProcess",
        "varByte",
        Primitive::Process(ProcessOp::VarByte),
    ),
    (
        "RawProcess",
        "entropy",
        Primitive::Process(ProcessOp::Entropy),
    ),
    ("RawProcess", "end", Primitive::Process(ProcessOp::End)),
    (
        "RawProcess",
        "commandBegin",
        Primitive::Process(ProcessOp::CommandBegin),
    ),
    (
        "RawProcess",
        "commandArgument",
        Primitive::Process(ProcessOp::CommandArgument),
    ),
    (
        "RawProcess",
        "commandVariable",
        Primitive::Process(ProcessOp::CommandVariable),
    ),
    (
        "RawProcess",
        "commandFolder",
        Primitive::Process(ProcessOp::CommandFolder),
    ),
    ("RawProcess", "start", Primitive::Process(ProcessOp::Start)),
    ("RawProcess", "pipe", Primitive::Process(ProcessOp::Pipe)),
    (
        "RawProcess",
        "pipeRead",
        Primitive::Process(ProcessOp::PipeRead),
    ),
    (
        "RawProcess",
        "pipeBuffered",
        Primitive::Process(ProcessOp::PipeBuffered),
    ),
    (
        "RawProcess",
        "pipeWrite",
        Primitive::Process(ProcessOp::PipeWrite),
    ),
    (
        "RawProcess",
        "pipeClose",
        Primitive::Process(ProcessOp::PipeClose),
    ),
    (
        "RawProcess",
        "pipeMove",
        Primitive::Process(ProcessOp::PipeMove),
    ),
    ("RawProcess", "drain", Primitive::Process(ProcessOp::Drain)),
    ("RawProcess", "wait", Primitive::Process(ProcessOp::Wait)),
    ("RawProcess", "kill", Primitive::Process(ProcessOp::Kill)),
    (
        "RawProcess",
        "release",
        Primitive::Process(ProcessOp::Release),
    ),
    (
        "RawProcess",
        "executable",
        Primitive::Process(ProcessOp::Executable),
    ),
    (
        "RawConsole",
        "readByte",
        Primitive::Console(ConsoleOp::ReadByte),
    ),
    (
        "RawConsole",
        "buffered",
        Primitive::Console(ConsoleOp::Buffered),
    ),
    (
        "RawConsole",
        "writeByte",
        Primitive::Console(ConsoleOp::WriteByte),
    ),
    ("RawConsole", "flush", Primitive::Console(ConsoleOp::Flush)),
    ("RawConsole", "error", Primitive::Console(ConsoleOp::Error)),
    ("RawFile", "open", Primitive::File(FileOp::Open)),
    ("RawFile", "readByte", Primitive::File(FileOp::ReadByte)),
    ("RawFile", "writeByte", Primitive::File(FileOp::WriteByte)),
    ("RawFile", "seek", Primitive::File(FileOp::Seek)),
    ("RawFile", "position", Primitive::File(FileOp::Position)),
    ("RawFile", "flush", Primitive::File(FileOp::Flush)),
    ("RawFile", "sync", Primitive::File(FileOp::Sync)),
    ("RawFile", "close", Primitive::File(FileOp::Close)),
    ("RawFile", "rename", Primitive::File(FileOp::Rename)),
    ("RawFile", "remove", Primitive::File(FileOp::Remove)),
    ("RawFile", "lastError", Primitive::File(FileOp::LastError)),
    ("RawFile", "system", Primitive::File(FileOp::System)),
    ("RawFile", "kind", Primitive::File(FileOp::Kind)),
    ("RawFile", "size", Primitive::File(FileOp::Size)),
    ("RawFile", "modified", Primitive::File(FileOp::Modified)),
    ("RawFile", "makeFolder", Primitive::File(FileOp::MakeFolder)),
    (
        "RawFile",
        "removeFolder",
        Primitive::File(FileOp::RemoveFolder),
    ),
    (
        "RawFile",
        "setPermissions",
        Primitive::File(FileOp::SetPermissions),
    ),
    ("RawFile", "list", Primitive::File(FileOp::List)),
    ("RawFile", "current", Primitive::File(FileOp::Current)),
    ("RawFile", "canonical", Primitive::File(FileOp::Canonical)),
    ("RawFile", "nameLength", Primitive::File(FileOp::NameLength)),
    ("RawFile", "nameByte", Primitive::File(FileOp::NameByte)),
    (
        "RawClock",
        "monotonic",
        Primitive::Clock(ClockOp::Monotonic),
    ),
    ("RawClock", "system", Primitive::Clock(ClockOp::System)),
    ("RawClock", "sleep", Primitive::Clock(ClockOp::Sleep)),
    ("RawNet", "lookup", Primitive::Net(NetOp::Lookup)),
    ("RawNet", "count", Primitive::Net(NetOp::Count)),
    (
        "RawNet",
        "addressLength",
        Primitive::Net(NetOp::AddressLength),
    ),
    ("RawNet", "addressByte", Primitive::Net(NetOp::AddressByte)),
    ("Math", "sqrt", Primitive::Math(MathOp::Sqrt)),
    ("Math", "floor", Primitive::Math(MathOp::Floor)),
    ("Math", "ceil", Primitive::Math(MathOp::Ceil)),
    ("Math", "round", Primitive::Math(MathOp::Round)),
    ("Math", "trunc", Primitive::Math(MathOp::Trunc)),
    ("Math", "abs", Primitive::Math(MathOp::Abs)),
    ("Math", "pow", Primitive::Math(MathOp::Pow)),
    ("Math", "exp", Primitive::Math(MathOp::Exp)),
    ("Math", "log", Primitive::Math(MathOp::Log)),
    ("Math", "log2", Primitive::Math(MathOp::Log2)),
    ("Math", "log10", Primitive::Math(MathOp::Log10)),
    ("Math", "sin", Primitive::Math(MathOp::Sin)),
    ("Math", "cos", Primitive::Math(MathOp::Cos)),
    ("Math", "tan", Primitive::Math(MathOp::Tan)),
    ("Math", "asin", Primitive::Math(MathOp::Asin)),
    ("Math", "acos", Primitive::Math(MathOp::Acos)),
    ("Math", "atan", Primitive::Math(MathOp::Atan)),
    ("Math", "atan2", Primitive::Math(MathOp::Atan2)),
    ("Math", "hypot", Primitive::Math(MathOp::Hypot)),
    ("Math", "pi", Primitive::Math(MathOp::Pi)),
    ("Math", "e", Primitive::Math(MathOp::E)),
    ("Math", "tau", Primitive::Math(MathOp::Tau)),
    ("Mem", "replace", Primitive::Mem(MemOp::Replace)),
    ("RawCell", "new", Primitive::Cell(CellOp::New)),
    ("RawCell", "get", Primitive::Cell(CellOp::Get)),
    ("RawCell", "getMut", Primitive::Cell(CellOp::GetMut)),
    (
        "RawCell",
        "getMutThrough",
        Primitive::Cell(CellOp::GetMutThrough),
    ),
    ("RawCell", "through", Primitive::Cell(CellOp::Through)),
    ("RawCell", "replace", Primitive::Cell(CellOp::Replace)),
    ("RawCell", "load", Primitive::Cell(CellOp::Load)),
    ("RawCell", "store", Primitive::Cell(CellOp::Store)),
    ("RawCell", "swap", Primitive::Cell(CellOp::Swap)),
    (
        "RawCell",
        "compareSwap",
        Primitive::Cell(CellOp::CompareSwap),
    ),
    ("RawCell", "fetchAdd", Primitive::Cell(CellOp::FetchAdd)),
    ("RawCell", "fetchSub", Primitive::Cell(CellOp::FetchSub)),
    ("RawCell", "fetchAnd", Primitive::Cell(CellOp::FetchAnd)),
    ("RawCell", "fetchOr", Primitive::Cell(CellOp::FetchOr)),
    ("RawCell", "wait", Primitive::Cell(CellOp::Wait)),
    ("RawCell", "wake", Primitive::Cell(CellOp::Wake)),
    ("Pointer", "of", Primitive::Pointer(PointerOp::Of)),
    ("Pointer", "read", Primitive::Pointer(PointerOp::Read)),
    ("Pointer", "offset", Primitive::Pointer(PointerOp::Offset)),
    ("Pointer", "cast", Primitive::Pointer(PointerOp::Cast)),
    ("PointerMut", "of", Primitive::Pointer(PointerOp::Of)),
    ("PointerMut", "read", Primitive::Pointer(PointerOp::Read)),
    ("PointerMut", "write", Primitive::Pointer(PointerOp::Write)),
    (
        "PointerMut",
        "offset",
        Primitive::Pointer(PointerOp::Offset),
    ),
    ("PointerMut", "cast", Primitive::Pointer(PointerOp::Cast)),
];

/// The primitive `ty.name` of the prelude, if it is one.
pub fn primitive(ty: &str, name: &str) -> Option<Primitive> {
    PRIMITIVES
        .iter()
        .find(|(owner, operation, _)| *owner == ty && *operation == name)
        .map(|(_, _, primitive)| *primitive)
}

/// A prelude type whose thread capabilities are not what its fields
/// suggest (03 §10.01).
#[derive(Clone, Copy, Debug)]
pub struct ThreadFact {
    pub ty: &'static str,
    pub send: Grant,
    pub sync: Grant,
    /// Why it lacks a capability, for the message.
    pub why: &'static str,
}

/// Whether a prelude type has a thread capability (03 §10.01).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grant {
    Yes,
    No,
    /// When every type argument is `Send` (if `send`) and `Sync` (if
    /// `sync`).
    IfArgs {
        send: bool,
        sync: bool,
    },
}

/// The prelude types the thread rules take from this table instead of
/// their fields (03 §10.01).
pub const THREAD_FACTS: &[ThreadFact] = &[
    ThreadFact {
        ty: "Arena",
        send: Grant::Yes,
        sync: Grant::No,
        why: "allocating from an arena changes it through a read of it",
    },
    ThreadFact {
        ty: "Global",
        send: Grant::Yes,
        sync: Grant::Yes,
        why: "",
    },
    ThreadFact {
        ty: "Rc",
        send: Grant::No,
        sync: Grant::No,
        why: "its owners count without atomics; share across threads with `Arc`",
    },
    ThreadFact {
        ty: "Arc",
        send: Grant::IfArgs {
            send: true,
            sync: true,
        },
        sync: Grant::IfArgs {
            send: true,
            sync: true,
        },
        why: "",
    },
    ThreadFact {
        ty: "WeakArc",
        send: Grant::IfArgs {
            send: true,
            sync: true,
        },
        sync: Grant::IfArgs {
            send: true,
            sync: true,
        },
        why: "",
    },
    ThreadFact {
        ty: "AtomicBool",
        send: Grant::Yes,
        sync: Grant::Yes,
        why: "",
    },
    ThreadFact {
        ty: "AtomicI32",
        send: Grant::Yes,
        sync: Grant::Yes,
        why: "",
    },
    ThreadFact {
        ty: "AtomicU32",
        send: Grant::Yes,
        sync: Grant::Yes,
        why: "",
    },
    ThreadFact {
        ty: "AtomicI64",
        send: Grant::Yes,
        sync: Grant::Yes,
        why: "",
    },
    ThreadFact {
        ty: "AtomicU64",
        send: Grant::Yes,
        sync: Grant::Yes,
        why: "",
    },
    ThreadFact {
        ty: "AtomicUsize",
        send: Grant::Yes,
        sync: Grant::Yes,
        why: "",
    },
    ThreadFact {
        ty: "AtomicPtr",
        send: Grant::Yes,
        sync: Grant::Yes,
        why: "",
    },
    ThreadFact {
        ty: "RawCell",
        send: Grant::IfArgs {
            send: true,
            sync: false,
        },
        sync: Grant::No,
        why: "it changes its value through a read of it without a lock",
    },
    ThreadFact {
        ty: "Cell",
        send: Grant::IfArgs {
            send: true,
            sync: false,
        },
        sync: Grant::No,
        why: "it changes its value through a read of the `Cell` without a lock; share it across threads in a `Mutex` or as an atomic",
    },
    ThreadFact {
        ty: "RefCell",
        send: Grant::IfArgs {
            send: true,
            sync: false,
        },
        sync: Grant::No,
        why: "its borrow flag changes without atomics; share it across threads in a `Mutex` or `RwLock`",
    },
    ThreadFact {
        ty: "Ref",
        send: Grant::No,
        sync: Grant::No,
        why: "it changes its `RefCell`'s borrow flag without atomics when it is dropped",
    },
    ThreadFact {
        ty: "RefMut",
        send: Grant::No,
        sync: Grant::No,
        why: "it changes its `RefCell`'s borrow flag without atomics when it is dropped",
    },
    ThreadFact {
        ty: "Mutex",
        send: Grant::IfArgs {
            send: true,
            sync: false,
        },
        sync: Grant::IfArgs {
            send: true,
            sync: false,
        },
        why: "it holds a value that is not `Send`",
    },
    ThreadFact {
        ty: "RwLock",
        send: Grant::IfArgs {
            send: true,
            sync: false,
        },
        sync: Grant::IfArgs {
            send: true,
            sync: true,
        },
        why: "its readers share the value, which must be `Send` and `Sync`",
    },
    ThreadFact {
        ty: "MutexGuard",
        send: Grant::No,
        sync: Grant::No,
        why: "it unlocks its lock when it is dropped, on the thread that locked it",
    },
    ThreadFact {
        ty: "ReadGuard",
        send: Grant::No,
        sync: Grant::No,
        why: "it unlocks its lock when it is dropped, on the thread that locked it",
    },
    ThreadFact {
        ty: "WriteGuard",
        send: Grant::No,
        sync: Grant::No,
        why: "it unlocks its lock when it is dropped, on the thread that locked it",
    },
    ThreadFact {
        ty: "Weak",
        send: Grant::No,
        sync: Grant::No,
        why: "its owners count without atomics; share across threads with `WeakArc`",
    },
];

/// The prelude types that have `Clone`, `Eq`, `Ord` and `Show` from their
/// parts, as a project's types do (01 §05.04.07). The other prelude types'
/// fields are the compiler's representation, so they have only the impls
/// the prelude writes or builds in.
pub const DERIVING_PRELUDE_TYPES: &[&str] = &[
    "Option",
    "Result",
    "Ordering",
    "IoError",
    "ByteOrder",
    "DecodeError",
    "ParseError",
    "Base64Alphabet",
    "Base32Alphabet",
    "IpAddress",
    "SocketAddress",
    "NetError",
    "JsonErrorKind",
    "JsonError",
    "Duration",
    "Date",
    "Time",
    "DateTime",
    "Path",
    "EntryKind",
    "DirectoryEntry",
    "ExitStatus",
    "Output",
];

/// The names a `@derive(…)` written from habit may give that a type has
/// with nothing written (01 §05.04.07): such an attribute is W0005, and
/// `struck format` removes it.
pub const DERIVED_ATTRIBUTE_NAMES: &[&str] = &["clone", "eq", "hash", "ord", "show"];

/// Whether `attribute` is a `@derive` naming only traits a type has from
/// its parts (W0005).
pub fn is_redundant_derive(attribute: &crate::ast::Attribute) -> bool {
    attribute.name == "derive"
        && attribute.arguments.iter().all(|argument| {
            matches!(
                argument,
                crate::ast::AttributeArgument::Identifier(name)
                    if DERIVED_ATTRIBUTE_NAMES.contains(&name.as_str())
            )
        })
}

/// The prelude types only the standard library may name (R0023): its own
/// way to reach memory (04 §11.01).
pub const PRIVATE_TYPES: &[&str] = &[
    "RawBuffer",
    "RawTable",
    "RawHandles",
    "HandleBook",
    "HandleSlot",
    "RawShared",
    "RawCell",
    "RawThread",
    "ThreadJob",
    "RawProcess",
    "RawConsole",
    "RawFile",
    "RawNet",
    "RawClock",
];

/// The standard-library layer of each prelude name outside `core`
/// (02 §08.02).
pub const LAYERS: &[(&str, crate::project::manifest::StlLayer)] = {
    use crate::project::manifest::StlLayer::{Alloc, Collections, Concurrent, Io, Json, Net};
    &[
        ("Box", Alloc),
        ("Arena", Alloc),
        ("Allocator", Alloc),
        ("Global", Alloc),
        ("AllocError", Alloc),
        ("RawShared", Alloc),
        ("Rc", Alloc),
        ("Arc", Alloc),
        ("WeakArc", Alloc),
        ("RefCell", Alloc),
        ("Ref", Alloc),
        ("RefMut", Alloc),
        ("Weak", Alloc),
        ("Vec", Collections),
        ("String", Collections),
        ("Array", Collections),
        ("Table", Collections),
        ("Row", Collections),
        ("RowMut", Collections),
        ("Handle", Collections),
        ("RawBuffer", Collections),
        ("RawTable", Collections),
        ("RawHandles", Collections),
        ("DecodeError", Collections),
        ("Base64Alphabet", Collections),
        ("Base32Alphabet", Collections),
        ("Hex", Collections),
        ("Base64", Collections),
        ("Base32", Collections),
        ("Sha256", Collections),
        ("Deque", Collections),
        ("PriorityQueue", Collections),
        ("BitSet", Collections),
        ("MapEntry", Collections),
        ("UnorderedMap", Collections),
        ("UnorderedSet", Collections),
        ("OrderedMap", Collections),
        ("OrderedSet", Collections),
        ("print", Io),
        ("IoError", Io),
        ("Reader", Io),
        ("Writer", Io),
        ("ByteReader", Io),
        ("BufferedReader", Io),
        ("BufferedWriter", Io),
        ("Process", Io),
        ("Env", Io),
        ("RawProcess", Io),
        ("Console", Io),
        ("StandardInput", Io),
        ("StandardOutput", Io),
        ("RawConsole", Io),
        ("FileMode", Io),
        ("File", Io),
        ("RawFile", Io),
        ("Path", Io),
        ("EntryKind", Io),
        ("DirectoryEntry", Io),
        ("Directory", Io),
        ("Command", Io),
        ("ExitStatus", Io),
        ("Output", Io),
        ("Pipe", Io),
        ("Child", Io),
        ("AtomicBool", Concurrent),
        ("AtomicI32", Concurrent),
        ("AtomicU32", Concurrent),
        ("AtomicI64", Concurrent),
        ("AtomicU64", Concurrent),
        ("AtomicUsize", Concurrent),
        ("AtomicPtr", Concurrent),
        ("Thread", Concurrent),
        ("JoinHandle", Concurrent),
        ("Scope", Concurrent),
        ("Mutex", Concurrent),
        ("MutexGuard", Concurrent),
        ("RwLock", Concurrent),
        ("ReadGuard", Concurrent),
        ("WriteGuard", Concurrent),
        ("IpAddress", Net),
        ("SocketAddress", Net),
        ("NetError", Net),
        ("Net", Net),
        ("RawNet", Net),
        ("Json", Json),
        ("JsonField", Json),
        ("JsonErrorKind", Json),
        ("JsonError", Json),
    ]
};

/// The layer of a prelude name; `None` for `core`, which is always on.
pub fn layer_of(name: &str) -> Option<crate::project::manifest::StlLayer> {
    LAYERS
        .iter()
        .find(|(owner, _)| *owner == name)
        .map(|(_, layer)| *layer)
}

/// The layer outside `core` whose file declares the method `member` of
/// the prelude type `owner` (`Random.fromEntropy` is `io`); `None` for a
/// method `core` declares. Read from the layer files, so a method moved
/// between them needs no edit here (02 §08.02.01).
pub fn member_layer(owner: &str, member: &str) -> Option<crate::project::manifest::StlLayer> {
    static MEMBERS: std::sync::OnceLock<Vec<(String, String, crate::project::manifest::StlLayer)>> =
        std::sync::OnceLock::new();
    MEMBERS
        .get_or_init(later_layer_members)
        .iter()
        .find(|(ty, name, _)| ty == owner && name == member)
        .map(|(_, _, layer)| *layer)
}

/// Each method the layer files after `core` declare, with its type and
/// its layer.
fn later_layer_members() -> Vec<(String, String, crate::project::manifest::StlLayer)> {
    use crate::project::manifest::StlLayer;
    let mut members = Vec::new();
    for (name, text) in super::PRELUDE_LAYERS
        .iter()
        .zip(super::prelude::SCHEMA_LAYERS)
        .skip(1)
    {
        let Some(layer) = StlLayer::ALL
            .into_iter()
            .find(|layer| layer.name() == *name)
        else {
            continue;
        };
        let Ok(source) = crate::source::SourceFile::new(super::PRELUDE_PATH, text.to_owned())
        else {
            continue;
        };
        for declaration in crate::parser::parse(&source).module.declarations {
            let crate::ast::DeclarationKind::Impl(block) = declaration.kind else {
                continue;
            };
            let ty = block.target.path.last().cloned().unwrap_or_default();
            for method in block.methods {
                members.push((ty.clone(), method.name, layer));
            }
        }
    }
    members
}

/// The M0007 message for `name`, of `layer` (02 §08.02.01).
pub fn layer_message(name: &str, layer: crate::project::manifest::StlLayer) -> String {
    format!(
        "`{name}` is in the standard library's `{}` layer, which `struck.json` doesn't enable; add \"{}\" to its `stl`",
        layer.name(),
        layer.name()
    )
}

/// A prelude type that reads through to the value it reaches (02 §06.04,
/// 02 §07.06): `*p`, `p.field` and a method call on `p` reach the value,
/// unless the type has a field or method of that name itself.
#[derive(Clone, Copy, Debug)]
pub struct ReadThrough {
    pub ty: &'static str,
    /// Whether the value can be written through it. Through `Rc` or `Ref`
    /// it is shared, so it reads as through `&T`.
    pub writable: bool,
    /// Whether it owns the value, so `*p` can be moved out of as `*b` of
    /// a box can. A guard only borrows its value.
    pub owns: bool,
}

pub const READ_THROUGH: &[ReadThrough] = &[
    ReadThrough {
        ty: "Box",
        writable: true,
        owns: true,
    },
    ReadThrough {
        ty: "Rc",
        writable: false,
        owns: false,
    },
    ReadThrough {
        ty: "Arc",
        writable: false,
        owns: false,
    },
    ReadThrough {
        ty: "Ref",
        writable: false,
        owns: false,
    },
    ReadThrough {
        ty: "RefMut",
        writable: true,
        owns: false,
    },
    ReadThrough {
        ty: "MutexGuard",
        writable: true,
        owns: false,
    },
    ReadThrough {
        ty: "ReadGuard",
        writable: false,
        owns: false,
    },
    ReadThrough {
        ty: "WriteGuard",
        writable: true,
        owns: false,
    },
];

/// The prelude type `name`'s read-through entry.
pub fn read_through(name: &str) -> Option<&'static ReadThrough> {
    READ_THROUGH.iter().find(|entry| entry.ty == name)
}

/// Whether the prelude function `name` is in scope only in a test module
/// (05 §13.08): `assert`.
pub fn test_only(name: &str) -> bool {
    name == "assert"
}

/// The trait whose implementors a type holds by reference: a collection
/// or box in an allocator `A` holds `&A` (03 §10.01).
pub const HELD_BY_REFERENCE: &str = "Allocator";

/// Whether a prelude body only calls itself (`let map(v, f) { return
/// Vec.map(v, f); };`, `let panic(message) { return panic(message); }`): a
/// placeholder, written so the declaration checks.
/// The compiler implements the operation: the interpreter runs it in
/// Rust, and lowering builds it at the call. Any other prelude body runs
/// in both (04 §11.02).
pub fn is_placeholder_body(function: &crate::ast::Function) -> bool {
    use crate::ast::{ExpressionKind, Statement};
    let Some(body) = &function.body else {
        return false;
    };
    let value = match (body.statements.as_slice(), &body.tail) {
        (
            [Statement::Return {
                value: Some(value), ..
            }],
            None,
        ) => value,
        ([], Some(value)) => value,
        _ => return false,
    };
    // `Slice.len(s)`: the type by name, not a field's method of the same
    // name (`this.value.cmp(&other.value)`), and the parameters passed on
    // unchanged, not a call of another type's operation of the same name
    // (`RawCell.load(&this.cell)`).
    let ExpressionKind::Call { callee, arguments } = &value.kind else {
        return false;
    };
    // A mark (`mut v`, `move f`) still passes the parameter on.
    let forwards = arguments.len() == function.parameters.len()
        && arguments.iter().zip(&function.parameters).all(|(argument, parameter)| {
            matches!(unmarked(argument), ExpressionKind::Name(name) if *name == parameter.name)
        });
    forwards
        && match &callee.kind {
            ExpressionKind::Field {
                value: owner,
                name: called,
            } => *called == function.name && matches!(owner.kind, ExpressionKind::Name(_)),
            ExpressionKind::Name(called) => *called == function.name,
            _ => false,
        }
}

/// The expression a mark (`mut v`, `move f`) applies to, or `argument`.
fn unmarked(argument: &crate::ast::Expression) -> &crate::ast::ExpressionKind {
    use crate::ast::{ExpressionKind, UnaryOperator};
    match &argument.kind {
        ExpressionKind::Unary {
            operator: UnaryOperator::Mut | UnaryOperator::Move,
            operand,
        } => &operand.kind,
        kind => kind,
    }
}

/// The inherent methods of the prelude file at `path` (`PRELUDE_PATH` for
/// the signatures, `PRELUDE_CODE_PATH` for the bodies), each with its type's
/// name, read with the parser.
#[cfg(test)]
pub(crate) fn prelude_methods(path: &str) -> Vec<(String, crate::ast::Function)> {
    let text = super::prelude_text(path).expect("a prelude path");
    let source =
        crate::source::SourceFile::new(path, text.to_owned()).expect("the prelude is small");
    let parsed = crate::parser::parse(&source);
    assert!(
        parsed.diagnostics.is_empty(),
        "the prelude parses {:?}",
        parsed.diagnostics
    );
    let mut methods = Vec::new();
    for declaration in parsed.module.declarations {
        let crate::ast::DeclarationKind::Impl(block) = declaration.kind else {
            continue;
        };
        if block.trait_ref.is_some() {
            continue;
        }
        let ty = block.target.path.last().cloned().unwrap_or_default();
        for method in block.methods {
            methods.push((ty.clone(), method));
        }
    }
    assert!(methods.len() > 100, "the scan finds the methods");
    methods
}
