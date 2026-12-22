//! Smart sort: the changed files in the order the code runs.

use rain_core::{FileDiff, FileDiffBuilder, FileStatus, LineKind};
use rain_triage::{Group, Input, Item, Sort, Triage, classify};

fn change(files: &[(&str, &str)]) -> (Vec<FileDiff>, Vec<String>, Vec<Option<String>>) {
    let diffs = files
        .iter()
        .map(|(path, text)| {
            let mut b = FileDiffBuilder::new(0, *path, FileStatus::Added);
            for (i, line) in text.lines().enumerate() {
                b.push_line(LineKind::Added, 0, i as u32 + 1, line);
            }
            b.finish()
        })
        .collect();
    let keys = files.iter().map(|(p, _)| (*p).to_owned()).collect();
    let texts = files.iter().map(|(_, t)| Some((*t).to_owned())).collect();
    (diffs, keys, texts)
}

fn sorted_with(files: &[(&str, &str)], whole: bool) -> Triage {
    let (files, keys, texts) = change(files);
    let none = vec![None; files.len()];
    classify(&Input {
        files: &files,
        keys: &keys,
        flow: Some(if whole { &texts } else { &none }),
        ..Input::default()
    })
}

fn sorted(files: &[(&str, &str)]) -> Triage {
    sorted_with(files, true)
}

fn names(t: &Triage) -> Vec<&str> {
    t.items.iter().map(|i| rain_triage::rules::file_name(&i.key)).collect()
}

fn item<'a>(t: &'a Triage, name: &str) -> &'a Item {
    t.items
        .iter()
        .find(|i| i.key.ends_with(name))
        .unwrap_or_else(|| panic!("no {name}"))
}

const NEST: [(&str, &str); 8] = [
    (
        "src/orders/audit.service.ts",
        "import { Injectable } from '@nestjs/common';\n@Injectable()\nexport class AuditService {\n  record(id: string) {}\n}\n",
    ),
    (
        "src/orders/dto/create-order.dto.ts",
        "export class CreateOrderDto {\n  sku: string;\n}\n",
    ),
    ("src/orders/loner.ts", "export const loner = () => 1;\n"),
    (
        "src/orders/order.repository.ts",
        "import { Order } from './order.entity';\nexport class OrderRepository {\n  save(o: Order) {}\n}\n",
    ),
    ("src/orders/order.entity.ts", "export class Order {\n  id: string;\n}\n"),
    (
        "src/orders/orders.controller.ts",
        "import { CreateOrderDto } from './dto/create-order.dto';\nimport { OrdersService } from './orders.service';\n\n@Controller('orders')\nexport class OrdersController {\n  constructor(private readonly orders: OrdersService) {}\n\n  @Post()\n  create(@Body() dto: CreateOrderDto) {\n    return this.orders.place(dto);\n  }\n}\n",
    ),
    (
        // Injected audit first, but saves before it records.
        "src/orders/orders.service.ts",
        "import { AuditService } from './audit.service';\nimport { OrderRepository } from '@app/orders/order.repository';\n\nexport class OrdersService {\n  constructor(\n    private readonly audit: AuditService,\n    private readonly repo: OrderRepository,\n  ) {}\n\n  async place(dto) {\n    // this.audit.record('in a comment')\n    const o = await this.repo.save(dto);\n    this.audit.record(`placed ${o.id}`);\n    return o;\n  }\n}\n",
    ),
    (
        "src/orders/orders.service.spec.ts",
        "import { OrdersService } from './orders.service';\ndescribe('x', () => {});\n",
    ),
];

#[test]
fn a_request_reads_from_the_controller_down_in_call_order() {
    let t = sorted(&NEST);
    assert_eq!(t.sort, Sort::Flow);
    assert_eq!(
        names(&t),
        [
            "orders.controller.ts",
            "orders.service.ts",
            "order.repository.ts",
            "audit.service.ts",
            "order.entity.ts",
            "create-order.dto.ts",
            "loner.ts",
            "orders.service.spec.ts",
        ]
    );
    let service = item(&t, "orders.service.ts").flow.clone().unwrap();
    assert_eq!((service.step, service.depth), (2, 1));
    assert_eq!(service.entry, "src/orders/orders.controller.ts");
    assert_eq!(service.from.as_deref(), Some("src/orders/orders.controller.ts"));
    assert_eq!(service.via.as_deref(), Some("place"));
    assert_eq!(item(&t, "order.repository.ts").flow.as_ref().unwrap().via.as_deref(), Some("save"));
    assert!(item(&t, "loner.ts").flow.is_none() && item(&t, "spec.ts").flow.is_none());
}

#[test]
fn the_order_does_not_depend_on_the_order_of_the_diff() {
    let mut back = NEST;
    back.reverse();
    assert_eq!(names(&sorted(&NEST)), names(&sorted(&back)));
}

#[test]
fn a_diff_without_whole_files_reads_the_same() {
    assert_eq!(names(&sorted_with(&NEST, false)), names(&sorted(&NEST)));
}

#[test]
fn smart_sort_mixes_the_risk_groups_and_keeps_their_counts() {
    let t = sorted(&NEST);
    assert_eq!(item(&t, "orders.controller.ts").group, Group::Must);
    assert_eq!(item(&t, "orders.service.ts").group, Group::Review);
    let groups: Vec<_> = t.groups.iter().map(|g| (g.group, g.count)).collect();
    assert_eq!(groups, [(Group::Must, 1), (Group::Review, 6), (Group::Tests, 1)]);
}

#[test]
fn off_it_changes_nothing() {
    let (files, keys, _) = change(&NEST);
    let t = classify(&Input {
        files: &files,
        keys: &keys,
        ..Input::default()
    });
    assert_eq!(t.sort, Sort::Risk);
    assert!(t.items.iter().all(|i| i.flow.is_none()));
    assert!(t.items.is_sorted_by_key(|i| i.group));
}

#[test]
fn kotlin_goes_from_the_screen_through_the_interface_to_its_implementation() {
    let t = sorted(&[
        (
            "app/src/main/java/x/data/RewardRepository.kt",
            "package x.data\ninterface RewardRepository {\n    suspend fun load(): List<Reward>\n}\n",
        ),
        (
            "app/src/main/java/x/data/RewardRepositoryImpl.kt",
            "package x.data\nclass RewardRepositoryImpl @Inject constructor(\n    private val api: RewardApi,\n) : RewardRepository {\n    override suspend fun load() = api.fetch()\n}\n",
        ),
        (
            "app/src/main/java/x/data/RewardApi.kt",
            "interface RewardApi {\n    suspend fun fetch(): List<Reward>\n}\n",
        ),
        ("app/src/main/java/x/model/Reward.kt", "data class Reward(val id: String)\n"),
        (
            "app/src/main/java/x/ui/RewardCard.kt",
            "@Composable\nfun RewardCard(reward: Reward) {\n    Text(reward.id)\n}\n",
        ),
        (
            "app/src/main/java/x/ui/RewardScreen.kt",
            "@Composable\nfun RewardScreen(viewModel: RewardViewModel) {\n    viewModel.refresh()\n    RewardCard(viewModel.first)\n}\n",
        ),
        (
            "app/src/main/java/x/ui/RewardViewModel.kt",
            "class RewardViewModel(private val repo: RewardRepository) : ViewModel() {\n    fun refresh() = repo.load()\n}\n",
        ),
    ]);
    assert_eq!(
        names(&t),
        [
            "RewardScreen.kt",
            "RewardViewModel.kt",
            "RewardRepository.kt",
            "RewardRepositoryImpl.kt",
            "RewardApi.kt",
            "RewardCard.kt",
            "Reward.kt",
        ]
    );
}

#[test]
fn an_implementation_stands_in_for_an_unchanged_interface() {
    let t = sorted(&[
        (
            "a/CartRepositoryImpl.kt",
            "class CartRepositoryImpl(private val db: Db) : CartRepository {\n    override fun load() = db.all()\n}\n",
        ),
        (
            "a/CartViewModel.kt",
            "class CartViewModel(private val repo: CartRepository) : ViewModel() {\n    fun go() = repo.load()\n}\n",
        ),
    ]);
    assert_eq!(names(&t), ["CartViewModel.kt", "CartRepositoryImpl.kt"]);
    assert_eq!(t.items[1].flow.as_ref().unwrap().via.as_deref(), Some("load"));
}

#[test]
fn swift_goes_from_the_view_to_the_view_model_to_the_service() {
    let t = sorted(&[
        (
            "App/CartService.swift",
            "protocol CartServicing {\n    func load() async\n}\nfinal class CartService: CartServicing {\n    func load() async {}\n}\n",
        ),
        (
            "App/CartView.swift",
            "struct CartView: View {\n    @StateObject private var model = CartViewModel()\n    var body: some View {\n        Text(\"it's\").onAppear { model.start() }\n    }\n}\n",
        ),
        (
            "App/CartViewModel.swift",
            "final class CartViewModel: ObservableObject {\n    private let service: CartServicing\n    func start() { Task { await service.load() } }\n}\n",
        ),
    ]);
    assert_eq!(names(&t), ["CartView.swift", "CartViewModel.swift", "CartService.swift"]);
    assert_eq!(t.items[1].flow.as_ref().unwrap().via.as_deref(), Some("start"));
}

#[test]
fn rust_python_and_go_follow_their_functions() {
    let rust = sorted(&[
        ("src/parse.rs", "pub fn parse_args() -> Args { read_env() }\n"),
        (
            "src/main.rs",
            "mod parse;\nfn main() {\n    let a = parse::parse_args();\n    run_all(a);\n}\n",
        ),
        ("src/work.rs", "pub fn run_all(a: Args) {}\n"),
    ]);
    assert_eq!(names(&rust), ["main.rs", "parse.rs", "work.rs"]);
    let python = sorted(&[
        ("shop/billing.py", "def charge_card(o):\n    pass\n"),
        (
            "shop/routes.py",
            "from shop import billing\n\ndef create(r):\n    return billing.charge_card(r)\n",
        ),
    ]);
    assert_eq!(names(&python), ["routes.py", "billing.py"]);
    let go = sorted(&[
        (
            "store/store.go",
            "package store\n\ntype OrderStore struct{}\n\nfunc (s *OrderStore) Save() {}\n",
        ),
        (
            "api/handler.go",
            "package api\n\ntype Handler struct {\n\tstore *store.OrderStore\n}\n\nfunc (h *Handler) Post() {\n\th.store.Save()\n}\n",
        ),
    ]);
    assert_eq!(names(&go), ["handler.go", "store.go"]);
}

#[test]
fn a_loop_ends_and_starts_at_its_first_layer() {
    let t = sorted(&[
        (
            "src/a.service.ts",
            "import { BController } from './b.controller';\nexport class AService { x() { BController.y(); } }\n",
        ),
        (
            "src/b.controller.ts",
            "import { AService } from './a.service';\nexport class BController { static y() { new AService(); } }\n",
        ),
    ]);
    assert_eq!(names(&t), ["b.controller.ts", "a.service.ts"]);
}

#[test]
fn a_name_two_files_define_or_a_comment_or_string_links_nothing() {
    let t = sorted(&[
        ("a/One.kt", "class Shared\n"),
        ("a/Two.kt", "class Shared\n"),
        (
            "a/User.kt",
            "class User {\n    // Lonely\n    val s = \"Lonely\"\n    val x = Shared()\n}\n",
        ),
        ("a/Lonely.kt", "class Lonely\n"),
    ]);
    assert!(t.items.iter().all(|i| i.flow.is_none()), "{:?}", t.items);
}

#[test]
fn imports_say_which_of_two_files_is_meant_and_pass_through_an_index() {
    let t = sorted(&[
        ("src/a/save.ts", "export function save() {}\n"),
        ("src/b/save.ts", "export function save() {}\n"),
        (
            "src/tools/index.ts",
            "export * from './format';\nexport { stamp } from './stamp';\n",
        ),
        ("src/tools/stamp.ts", "export const stamp = () => 1;\n"),
        (
            "src/page.tsx",
            "import { save as store } from './b/save';\nimport { stamp } from './tools';\nexport const Page = () => {\n  stamp();\n  store();\n};\n",
        ),
    ]);
    assert_eq!(names(&t)[..3], ["page.tsx", "stamp.ts", "save.ts"]);
    assert!(item(&t, "b/save.ts").flow.is_some() && item(&t, "a/save.ts").flow.is_none());
}

#[test]
fn odd_text_neither_hangs_nor_panics() {
    for text in [
        "`${",
        "`${`${a}`}`",
        "\"\\",
        "'",
        "/*",
        "class",
        "import {",
        "r#\"",
        "fun <",
        "é`${é}`",
        "type (",
        "export type",
        "impl",
    ] {
        for path in [
            "a.ts", "a.kt", "a.rs", "a.go", "a.py", "a.swift", "a.cs", "a.php", "a.rb", "a.dart", "a.c",
        ] {
            sorted(&[(path, text), ("b.ts", "import { a } from './a';\na();\n")]);
        }
    }
}

#[test]
fn a_route_reaches_the_controller_before_the_service_it_creates_first() {
    let t = sorted(&[
        (
            "src/routes/orders.route.ts",
            "import { OrdersController } from '../orders/orders.controller';\nimport { OrdersService } from '../orders/orders.service';\nconst service = new OrdersService();\nconst controller = new OrdersController(service);\nrouter.get('/', controller.list);\n",
        ),
        (
            "src/orders/orders.controller.ts",
            "import { OrdersService } from './orders.service';\nexport class OrdersController {\n  constructor(private s: OrdersService) {}\n  list = () => this.s.all();\n}\n",
        ),
        ("src/orders/orders.service.ts", "export class OrdersService {\n  all() {}\n}\n"),
    ]);
    assert_eq!(names(&t), ["orders.route.ts", "orders.controller.ts", "orders.service.ts"]);
}

#[test]
fn a_method_of_the_language_is_not_a_call_into_the_file() {
    let t = sorted(&[
        (
            "src/list.controller.ts",
            "import { Row } from './row';\nimport { load } from './load';\nexport class ListController {\n  all(rows: Row[]) {\n    rows.map(String);\n    return load();\n  }\n}\n",
        ),
        ("src/load.ts", "export async function load() {}\n"),
        ("src/row.ts", "export class Row {\n  id: string;\n}\n"),
    ]);
    assert_eq!(names(&t), ["list.controller.ts", "load.ts", "row.ts"]);
    assert_eq!(item(&t, "row.ts").flow.as_ref().unwrap().via, None);
}

#[test]
fn a_service_that_is_only_an_interface_keeps_its_place() {
    let t = sorted(&[
        (
            "a/ApiService.kt",
            "interface ApiService {\n    suspend fun pages(): List<Page>\n}\n",
        ),
        ("a/Page.kt", "data class Page(val id: String)\n"),
        (
            "a/PageRepository.kt",
            "class PageRepository(private val api: ApiService) {\n    suspend fun load(): List<Page> = api.pages()\n}\n",
        ),
    ]);
    assert_eq!(names(&t), ["PageRepository.kt", "ApiService.kt", "Page.kt"]);
}
