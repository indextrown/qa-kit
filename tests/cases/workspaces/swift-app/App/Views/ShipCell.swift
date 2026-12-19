import UIKit

final class ShipCell: UITableViewCell {
    let nameLabel = UILabel()
    let iconView = UIImageView()
    let header = HeaderView()
}

class ShipListViewController: UITableViewController {
    let emptyView = EmptyView()
}

class GridViewController: UICollectionViewController {
}

final class EmptyView: UIView { let messageLabel = UILabel() }

struct ShipModel { let name: String }
enum Tab { case home }
protocol Configurable {}
typealias Handler = () -> Void

final class Loader<T: Decodable>: NSObject where T: Equatable {
    let spinner = UIActivityIndicatorView()
}

class ListCell: UICollectionViewListCell {
    let detailLabel = UILabel()
}

final class SpecialCell: ListCell {
    let extraLabel = UILabel()
}

final class Panel: SDKPanelView {
    let panelLabel = UILabel()
}

final class ProfileVC: ThirdPartyViewController {
    let avatarView = UIImageView()
}
